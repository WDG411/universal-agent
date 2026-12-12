"""自有音色模型包注册表（Strategy + Registry 模式，遵循开闭原则）。

上传 `.zip` 音色包时由注册表按顺序自动识别引擎类型并执行防 Zip Slip / Zip Bomb 校验：
- `local:sherpa-onnx`：识别 `.onnx` + `tokens.txt`（可选 `espeak-ng-data/`）
- `local:gpt-sovits`：识别 `.ckpt` + `.pth`（可选参考音频 `.wav`/`.flac`/`.mp3`、参考文本 `.txt` 或 `manifest.json`）

后续新增任意开源语音引擎只需注册新的 `VoicePackageHandler`，无需修改 `VoiceService` 或 HTTP 路由。
"""

from __future__ import annotations

from dataclasses import dataclass
import io
import json
from pathlib import Path
import threading
from typing import BinaryIO, Protocol
import zipfile

from .archive_manager import is_offline_tts_ready
from .audio_codec import SpeechInputError
from .onnx_package import (
    MAX_ONNX_ARCHIVE_FILES,
    MAX_ONNX_SINGLE_FILE_BYTES,
    MAX_ONNX_UNCOMPRESSED_BYTES,
    _iter_safe_entries,
)

LOCAL_GPTSOVITS_TTS_MODEL_ID = "local:gpt-sovits"
MAX_GPTSOVITS_UNCOMPRESSED_BYTES = 2 * 1024 * 1024 * 1024  # 2 GiB（兼容双版本权重包）
MAX_GPTSOVITS_SINGLE_FILE_BYTES = 1024 * 1024 * 1024       # 1 GiB
_AUDIO_SUFFIXES = frozenset({".wav", ".flac", ".mp3"})
_COPY_CHUNK_SIZE = 64 * 1024

_GPTSOVITS_CACHE_MAX = 256
_gptsovits_cache_lock = threading.Lock()
_gptsovits_ready_cache: dict[
    Path,
    tuple[tuple[int, int, int], tuple[tuple[Path, int, int], ...]],
] = {}
_gptsovits_assets_cache: dict[
    Path,
    tuple[tuple[int, int, int], tuple[tuple[Path, int, int], ...], "GptSovitsVoiceAssets"],
] = {}


def _dir_stat_key(voice_dir: Path) -> tuple[int, int, int] | None:
    try:
        st = voice_dir.stat()
    except OSError:
        return None
    if not voice_dir.is_dir():
        return None
    return (st.st_dev, st.st_ino, st.st_mtime_ns)


def _files_stat_fresh(tracked: tuple[tuple[Path, int, int], ...]) -> bool:
    for path, expected_mtime_ns, expected_size in tracked:
        try:
            st = path.stat()
        except OSError:
            return False
        if st.st_mtime_ns != expected_mtime_ns or st.st_size != expected_size:
            return False
    return True


def _snapshot_file_stats(paths: list[Path]) -> tuple[tuple[Path, int, int], ...]:
    snaps: list[tuple[Path, int, int]] = []
    seen: set[Path] = set()
    for path in paths:
        if path in seen:
            continue
        seen.add(path)
        try:
            st = path.stat()
        except OSError:
            continue
        snaps.append((path, st.st_mtime_ns, st.st_size))
    return tuple(snaps)


def clear_gptsovits_asset_cache(voice_dir: Path | None = None) -> None:
    """清理 GPT-SoVITS 目录就绪与资产定位缓存（用于目录删除/替换或测试隔离）。"""
    with _gptsovits_cache_lock:
        if voice_dir is None:
            _gptsovits_ready_cache.clear()
            _gptsovits_assets_cache.clear()
            return
        resolved = voice_dir.resolve()
        _gptsovits_ready_cache.pop(resolved, None)
        _gptsovits_assets_cache.pop(resolved, None)


@dataclass(frozen=True, slots=True)
class DetectedVoicePackage:
    """音色包校验与引擎探测结果。"""

    model_id: str
    engine_label: str


@dataclass(frozen=True, slots=True)
class GptSovitsVoiceAssets:
    """解压后的 GPT-SoVITS 音色资产定位结果。"""

    gpt_weights: Path
    sovits_weights: Path
    ref_audio: Path | None
    ref_text: str
    ref_lang: str


class VoicePackageHandler(Protocol):
    """单个自有音色包引擎的探测、安全校验与运行时目录就绪检测策略接口。"""

    @property
    def model_id(self) -> str: ...

    @property
    def engine_label(self) -> str: ...

    @property
    def max_uncompressed_bytes(self) -> int: ...

    @property
    def max_single_file_bytes(self) -> int: ...

    @property
    def max_files(self) -> int: ...

    def matches(self, entry_parts: list[tuple[str, ...]]) -> bool: ...

    def validate_assets(self, entry_parts: list[tuple[str, ...]]) -> None: ...

    def is_dir_ready(self, voice_dir: Path) -> bool: ...


class SherpaOnnxPackageHandler:
    model_id = "local:sherpa-onnx"
    engine_label = "sherpa-onnx"
    max_uncompressed_bytes = MAX_ONNX_UNCOMPRESSED_BYTES
    max_single_file_bytes = MAX_ONNX_SINGLE_FILE_BYTES
    max_files = MAX_ONNX_ARCHIVE_FILES

    def matches(self, entry_parts: list[tuple[str, ...]]) -> bool:
        return any(parts[-1].lower().endswith(".onnx") for parts in entry_parts)

    def validate_assets(self, entry_parts: list[tuple[str, ...]]) -> None:
        has_onnx = any(parts[-1].lower().endswith(".onnx") for parts in entry_parts)
        has_tokens = any(parts[-1] == "tokens.txt" for parts in entry_parts)
        if not has_onnx:
            raise SpeechInputError("音色包中未找到 .onnx 模型文件")
        if not has_tokens:
            raise SpeechInputError("音色包中未找到 tokens.txt 词表文件")

    def is_dir_ready(self, voice_dir: Path) -> bool:
        return is_offline_tts_ready(voice_dir)


class GptSovitsPackageHandler:
    model_id = LOCAL_GPTSOVITS_TTS_MODEL_ID
    engine_label = "GPT-SoVITS"
    max_uncompressed_bytes = MAX_GPTSOVITS_UNCOMPRESSED_BYTES
    max_single_file_bytes = MAX_GPTSOVITS_SINGLE_FILE_BYTES
    max_files = MAX_ONNX_ARCHIVE_FILES

    def matches(self, entry_parts: list[tuple[str, ...]]) -> bool:
        names = [parts[-1].lower() for parts in entry_parts]
        return any(name.endswith(".ckpt") for name in names) or any(name.endswith(".pth") for name in names)

    def validate_assets(self, entry_parts: list[tuple[str, ...]]) -> None:
        names = [parts[-1].lower() for parts in entry_parts]
        has_ckpt = any(name.endswith(".ckpt") for name in names)
        has_pth = any(name.endswith(".pth") for name in names)
        if not has_ckpt:
            raise SpeechInputError("GPT-SoVITS 音色包中未找到 .ckpt 权重文件")
        if not has_pth:
            raise SpeechInputError("GPT-SoVITS 音色包中未找到 .pth 权重文件")

    def is_dir_ready(self, voice_dir: Path) -> bool:
        return is_gptsovits_dir_ready(voice_dir)


class VoicePackageRegistry:
    """自有音色包处理器注册表：统一执行安全校验、运行时目录检测并分发到匹配的引擎处理器。"""

    def __init__(self, handlers: tuple[VoicePackageHandler, ...] = ()) -> None:
        self._handlers: list[VoicePackageHandler] = list(handlers)
        self._by_model_id: dict[str, VoicePackageHandler] = {h.model_id: h for h in handlers}

    def register(self, handler: VoicePackageHandler) -> None:
        self._handlers.append(handler)
        self._by_model_id[handler.model_id] = handler

    def is_registered(self, model_id: str) -> bool:
        return model_id in self._by_model_id

    def get(self, model_id: str) -> VoicePackageHandler | None:
        return self._by_model_id.get(model_id)

    def is_dir_ready(self, model_id: str, voice_dir: Path) -> bool:
        handler = self._by_model_id.get(model_id)
        if handler is not None:
            return handler.is_dir_ready(voice_dir)
        return is_offline_tts_ready(voice_dir)

    def inspect_and_validate(self, archive: bytes | BinaryIO) -> DetectedVoicePackage:
        """逐块读取音色包，完成完整性、解压限制与资产校验。"""
        try:
            zf = zipfile.ZipFile(io.BytesIO(archive) if isinstance(archive, bytes) else archive)
        except zipfile.BadZipFile as exc:
            raise SpeechInputError("请上传有效的 .zip 音色模型包") from exc

        with zf:
            max_files_cap = max((h.max_files for h in self._handlers), default=MAX_ONNX_ARCHIVE_FILES)
            entries = _iter_safe_entries(zf, max_files=max_files_cap)
            entry_parts = [parts for _, parts in entries]

            handler = next((h for h in self._handlers if h.matches(entry_parts)), None)
            if handler is None:
                raise SpeechInputError(
                    "未识别的音色模型包格式：请上传含 .onnx + tokens.txt 或 GPT-SoVITS（.ckpt + .pth）的 .zip 压缩包"
                )

            if len(entries) > handler.max_files:
                raise SpeechInputError(f"音色包文件数量超过上限（最多 {handler.max_files} 个文件）")

            handler.validate_assets(entry_parts)

            total_bytes = 0
            for info, _ in entries:
                file_bytes = 0
                try:
                    with zf.open(info, "r") as src:
                        while chunk := src.read(_COPY_CHUNK_SIZE):
                            file_bytes += len(chunk)
                            total_bytes += len(chunk)
                            if file_bytes > handler.max_single_file_bytes:
                                raise SpeechInputError("音色包内单个文件解压体积超过安全上限")
                            if total_bytes > handler.max_uncompressed_bytes:
                                raise SpeechInputError("音色包解压后总体积超过安全上限")
                except zipfile.BadZipFile as exc:
                    raise SpeechInputError("音色模型包已损坏，请重新打包后上传") from exc

            return DetectedVoicePackage(model_id=handler.model_id, engine_label=handler.engine_label)


def _pick_preferred_weight(files: list[Path]) -> Path:
    """双版本打包（如 v2 + v2Pro）时优先选择 v2pro，其余按路径稳定排序。"""
    def _rank(path: Path) -> tuple[int, str]:
        lowered = path.as_posix().lower()
        prefer = 0 if "v2pro" in lowered else 1
        return (prefer, lowered)

    return sorted(files, key=_rank)[0]


def is_gptsovits_dir_ready(voice_dir: Path) -> bool:
    dir_key = _dir_stat_key(voice_dir)
    if dir_key is None:
        return False
    resolved = voice_dir.resolve()
    with _gptsovits_cache_lock:
        cached = _gptsovits_ready_cache.get(resolved)
    if cached is not None and cached[0] == dir_key and _files_stat_fresh(cached[1]):
        return True

    ckpt = next((p for p in voice_dir.rglob("*.ckpt") if p.is_file()), None)
    pth = next((p for p in voice_dir.rglob("*.pth") if p.is_file()), None) if ckpt is not None else None
    if ckpt is not None and pth is not None:
        tracked = _snapshot_file_stats([ckpt, pth])
        with _gptsovits_cache_lock:
            if len(_gptsovits_ready_cache) >= _GPTSOVITS_CACHE_MAX:
                _gptsovits_ready_cache.clear()
            _gptsovits_ready_cache[resolved] = (dir_key, tracked)
        return True

    with _gptsovits_cache_lock:
        _gptsovits_ready_cache.pop(resolved, None)
    return False


def find_gptsovits_voice_assets(voice_dir: Path) -> GptSovitsVoiceAssets:
    """从已解压的 GPT-SoVITS 音色包目录中定位权重、参考音频与参考文本（基于目录/文件 mtime_ns 缓存）。"""
    dir_key = _dir_stat_key(voice_dir)
    resolved = voice_dir.resolve()
    if dir_key is not None:
        with _gptsovits_cache_lock:
            cached = _gptsovits_assets_cache.get(resolved)
        if cached is not None and cached[0] == dir_key and _files_stat_fresh(cached[1]):
            return cached[2]

    manifest_path = next((p for p in sorted(voice_dir.rglob("manifest.json")) if p.is_file()), None)
    manifest: dict[str, object] = {}
    if manifest_path is not None:
        try:
            loaded = json.loads(manifest_path.read_text(encoding="utf-8"))
            if isinstance(loaded, dict):
                manifest = loaded
        except Exception:  # noqa: BLE001
            manifest = {}

    def _resolve_manifest_file(key: str) -> Path | None:
        raw = manifest.get(key)
        if not isinstance(raw, str) or not raw.strip():
            return None
        base = manifest_path.parent if manifest_path is not None else voice_dir
        candidate = (base / raw.strip()).resolve()
        root = resolved
        if (root in candidate.parents or candidate == root) and candidate.is_file():
            return candidate
        return None

    ckpts = [p for p in voice_dir.rglob("*.ckpt") if p.is_file()]
    pths = [p for p in voice_dir.rglob("*.pth") if p.is_file()]
    if not ckpts:
        raise SpeechInputError("GPT-SoVITS 音色包中未找到 .ckpt 权重文件")
    if not pths:
        raise SpeechInputError("GPT-SoVITS 音色包中未找到 .pth 权重文件")

    gpt_weights = _resolve_manifest_file("gpt_weights") or _pick_preferred_weight(ckpts)
    sovits_weights = _resolve_manifest_file("sovits_weights") or _pick_preferred_weight(pths)

    ref_audio = _resolve_manifest_file("ref_audio")
    if ref_audio is None:
        audios = sorted(
            p for p in voice_dir.rglob("*")
            if p.is_file() and p.suffix.lower() in _AUDIO_SUFFIXES and "sample" not in p.as_posix().lower()
        )
        if not audios:
            audios = sorted(p for p in voice_dir.rglob("*") if p.is_file() and p.suffix.lower() in _AUDIO_SUFFIXES)
        ref_audio = audios[0] if audios else None

    ref_text = str(manifest.get("ref_text") or "").strip()
    sidecar_path: Path | None = None
    if not ref_text and ref_audio is not None:
        sidecar = ref_audio.with_suffix(".txt")
        if sidecar.is_file():
            sidecar_path = sidecar
            ref_text = sidecar.read_text(encoding="utf-8").strip()
    ref_lang = str(manifest.get("ref_lang") or "zh").strip() or "zh"

    assets = GptSovitsVoiceAssets(
        gpt_weights=gpt_weights,
        sovits_weights=sovits_weights,
        ref_audio=ref_audio,
        ref_text=ref_text,
        ref_lang=ref_lang,
    )
    if dir_key is not None:
        tracked_paths = [gpt_weights, sovits_weights]
        if manifest_path is not None:
            tracked_paths.append(manifest_path)
        if ref_audio is not None:
            tracked_paths.append(ref_audio)
        if sidecar_path is not None:
            tracked_paths.append(sidecar_path)
        tracked_stats = _snapshot_file_stats(tracked_paths)
        with _gptsovits_cache_lock:
            if len(_gptsovits_assets_cache) >= _GPTSOVITS_CACHE_MAX:
                _gptsovits_assets_cache.clear()
            _gptsovits_assets_cache[resolved] = (dir_key, tracked_stats, assets)
    return assets


VOICE_PACKAGE_REGISTRY = VoicePackageRegistry(
    handlers=(
        SherpaOnnxPackageHandler(),
        GptSovitsPackageHandler(),
    )
)


def is_self_owned_voice(model_id: str) -> bool:
    """判断音色是否属于用户自有导入的本地/自托管音色包（不走云端复刻计费接口）。"""
    return VOICE_PACKAGE_REGISTRY.is_registered(model_id)
