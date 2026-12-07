"""本地免费语音能力：sherpa-onnx + SenseVoiceSmall 离线 ASR、edge-tts 免费播报、离线 Piper 兜底音色及自有 .onnx 音色包管理。"""

from __future__ import annotations

import asyncio
from collections import OrderedDict
from collections.abc import AsyncGenerator, Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
import io
import json
from pathlib import Path
import shutil
import tarfile
import tempfile
import threading
import urllib.parse
import urllib.request
import wave
import zipfile

from app.core.logging import get_logger

from .dashscope import SpeechInputError, SpeechProviderError

logger = get_logger(__name__)

LOCAL_ASR_SENSEVOICE_ID = "local:sensevoice-small"
LOCAL_ASR_SENSEVOICE_LABEL = "SenseVoiceSmall"
LOCAL_ONNX_TTS_MODEL_ID = "local:sherpa-onnx"
LOCAL_OFFLINE_TTS_HUAYAN_ID = "local:sherpa-onnx:zh_CN-huayan-medium"
LOCAL_OFFLINE_TTS_HUAYAN_LABEL = "华研"
LOCAL_OFFLINE_TTS_PREVIEW = "你好，我是你的语音助手，你可以直接跟我说话。"

_HF_MIRROR_BASE = "https://hf-mirror.com"
_DOWNLOAD_HEADERS = {"User-Agent": "agent-react-downloader/1.0"}

_SENSEVOICE_HF_REPO = "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17"
_SENSEVOICE_ARCHIVE = "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17.tar.bz2"
_SENSEVOICE_DOWNLOAD_URLS = (
    f"https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/{_SENSEVOICE_ARCHIVE}",
)

_OFFLINE_TTS_HF_REPO = "csukuangfj/vits-piper-zh_CN-huayan-medium"
_OFFLINE_TTS_ARCHIVE = "vits-piper-zh_CN-huayan-medium.tar.bz2"
_OFFLINE_TTS_DOWNLOAD_URLS = (
    f"https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/{_OFFLINE_TTS_ARCHIVE}",
)


@dataclass(frozen=True, slots=True)
class BuiltinEdgeVoice:
    id: str
    voice_name: str
    label: str
    preview_text: str


BUILTIN_EDGE_VOICES: tuple[BuiltinEdgeVoice, ...] = (
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-XiaoxiaoNeural",
        voice_name="zh-CN-XiaoxiaoNeural",
        label="晓晓",
        preview_text="你好，我是晓晓，你可以直接跟我说话。",
    ),
    BuiltinEdgeVoice(
        id="local:edge-tts:zh-CN-YunxiNeural",
        voice_name="zh-CN-YunxiNeural",
        label="云希",
        preview_text="你好，我是云希，你可以直接跟我说话。",
    ),
)
_EDGE_VOICE_BY_ID: dict[str, BuiltinEdgeVoice] = {v.id: v for v in BUILTIN_EDGE_VOICES}


@dataclass(slots=True)
class _ModelArchiveManager:
    """统一管理本地语音模型的单飞下载（优先 hf-mirror 直拉文件树，回退 GitHub 压缩包）、原子落盘与按需后台重试。"""

    display_name: str
    archive_name: str
    default_urls: tuple[str, ...]
    ready_check: Callable[[Path], bool]
    copy_files: tuple[str, ...] | None = None
    hf_repo: str | None = None
    hf_files: tuple[str, ...] = ()
    hf_dirs: tuple[str, ...] = ()
    _lock: threading.Lock = field(default_factory=threading.Lock, init=False)
    _downloading: bool = field(default=False, init=False)

    @property
    def is_downloading(self) -> bool:
        return self._downloading

    def schedule_background_download(self, model_dir: Path) -> bool:
        """若模型尚未就绪且当前没有进行中的下载，启动守护线程按需重试。"""
        if self.ready_check(model_dir) or self._downloading:
            return False
        thread = threading.Thread(
            target=self.ensure_downloaded,
            args=(model_dir,),
            name=f"voice-dl-{self.display_name}",
            daemon=True,
        )
        thread.start()
        return True

    def ensure_downloaded(self, model_dir: Path, *, urls: tuple[str, ...] | None = None) -> bool:
        if self.ready_check(model_dir):
            return True
        if not self._lock.acquire(blocking=False):
            return False
        self._downloading = True
        try:
            if self.ready_check(model_dir):
                return True
            model_dir.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(prefix="voice_model_") as tmp:
                tmp_path = Path(tmp)
                staged_dir: Path | None = None

                # 默认优先通过国内 hf-mirror 直拉仓库文件（避免 .tar.bz2 404 及无用 fp32 大文件）
                if urls is None and self.hf_repo:
                    hf_stage = tmp_path / "hf_stage"
                    if self._fetch_hf_repo(hf_stage):
                        staged_dir = hf_stage

                if staged_dir is None:
                    resolved_urls = self.default_urls if urls is None else urls
                    archive_path = tmp_path / self.archive_name
                    if not resolved_urls or not self._fetch_archive(archive_path, resolved_urls):
                        logger.warning("本地语音模型自动下载失败", model=self.display_name)
                        return False
                    extract_root = tmp_path / "extract"
                    extract_root.mkdir(parents=True, exist_ok=True)
                    with tarfile.open(archive_path, "r:bz2") as tar:
                        tar.extractall(path=extract_root)
                    extracted_dirs = [p for p in extract_root.iterdir() if p.is_dir()]
                    if not extracted_dirs:
                        logger.warning("语音模型压缩包结构异常，未找到模型目录", model=self.display_name)
                        return False
                    staged_dir = extracted_dirs[0]

                self._commit_files(staged_dir, model_dir)

            ready = self.ready_check(model_dir)
            if ready:
                logger.info("本地语音模型已自动就绪", model=self.display_name, model_dir=str(model_dir))
            return ready
        except Exception:  # noqa: BLE001
            logger.warning("本地语音模型自动下载流程异常", model=self.display_name, exc_info=True)
            return False
        finally:
            self._downloading = False
            self._lock.release()

    def _list_hf_dir_files(self, subdir: str) -> list[str]:
        assert self.hf_repo is not None
        quoted_dir = urllib.parse.quote(subdir, safe="/")
        api_url = f"{_HF_MIRROR_BASE}/api/models/{self.hf_repo}/tree/main/{quoted_dir}?recursive=true"
        req = urllib.request.Request(api_url, headers=_DOWNLOAD_HEADERS)
        with urllib.request.urlopen(req, timeout=30) as resp:
            items = json.loads(resp.read().decode("utf-8"))
        return [str(item["path"]) for item in items if item.get("type") == "file" and item.get("path")]

    def _download_hf_file(self, rel_path: str, stage_dir: Path) -> None:
        assert self.hf_repo is not None
        quoted_path = urllib.parse.quote(rel_path, safe="/")
        url = f"{_HF_MIRROR_BASE}/{self.hf_repo}/resolve/main/{quoted_path}"
        dest = stage_dir / rel_path
        dest.parent.mkdir(parents=True, exist_ok=True)
        req = urllib.request.Request(url, headers=_DOWNLOAD_HEADERS)
        with urllib.request.urlopen(req, timeout=180) as resp, dest.open("wb") as out:
            shutil.copyfileobj(resp, out)

    def _fetch_hf_repo(self, stage_dir: Path) -> bool:
        try:
            stage_dir.mkdir(parents=True, exist_ok=True)
            rel_paths = list(self.hf_files)
            for subdir in self.hf_dirs:
                rel_paths.extend(self._list_hf_dir_files(subdir))
            if not rel_paths:
                return False
            logger.info(
                "开始从国内镜像下载本地语音模型",
                model=self.display_name,
                repo=self.hf_repo,
                file_count=len(rel_paths),
            )
            max_workers = min(6, len(rel_paths))
            with ThreadPoolExecutor(max_workers=max_workers) as pool:
                futures = [pool.submit(self._download_hf_file, rel_path, stage_dir) for rel_path in rel_paths]
                for future in futures:
                    future.result()
            return True
        except Exception as exc:  # noqa: BLE001
            logger.warning(
                "国内镜像直拉模型文件失败，将回退至压缩包源",
                model=self.display_name,
                repo=self.hf_repo,
                reason=str(exc),
            )
            return False

    def _fetch_archive(self, archive_path: Path, urls: tuple[str, ...]) -> bool:
        for url in urls:
            try:
                logger.info("开始下载本地语音模型压缩包", model=self.display_name, url=url)
                req = urllib.request.Request(url, headers=_DOWNLOAD_HEADERS)
                with urllib.request.urlopen(req, timeout=180) as resp, archive_path.open("wb") as out:
                    shutil.copyfileobj(resp, out)
                return True
            except Exception as exc:  # noqa: BLE001
                logger.warning("本地语音模型下载源不可用，尝试下一个镜像", model=self.display_name, url=url, reason=str(exc))
        return False

    def _commit_files(self, src_dir: Path, model_dir: Path) -> None:
        """先落盘数据目录与权重，最后原子提交 tokens.txt，确保就绪检测具备原子性。"""
        if self.copy_files is not None:
            ordered = sorted(self.copy_files, key=lambda name: name == "tokens.txt")
            for filename in ordered:
                src = src_dir / filename
                if not src.is_file():
                    continue
                staging = model_dir / f".{filename}.tmp"
                shutil.copy2(src, staging)
                staging.replace(model_dir / filename)
            return

        items = sorted(src_dir.iterdir(), key=lambda p: p.name == "tokens.txt")
        for item in items:
            dest = model_dir / item.name
            if item.is_dir():
                shutil.copytree(item, dest, dirs_exist_ok=True)
            elif item.is_file():
                staging = model_dir / f".{item.name}.tmp"
                shutil.copy2(item, staging)
                staging.replace(dest)


def is_sensevoice_ready(model_dir: Path) -> bool:
    if not model_dir.is_dir():
        return False
    has_onnx = (model_dir / "model.int8.onnx").is_file() or (model_dir / "model.onnx").is_file() or any(
        p.is_file() for p in model_dir.glob("*.onnx")
    )
    return has_onnx and (model_dir / "tokens.txt").is_file()


def is_offline_tts_ready(model_dir: Path) -> bool:
    if not model_dir.is_dir():
        return False
    return any(p.is_file() for p in model_dir.rglob("*.onnx")) and any(
        p.is_file() for p in model_dir.rglob("tokens.txt")
    )


_sensevoice_manager = _ModelArchiveManager(
    display_name="SenseVoiceSmall",
    archive_name=_SENSEVOICE_ARCHIVE,
    default_urls=_SENSEVOICE_DOWNLOAD_URLS,
    ready_check=is_sensevoice_ready,
    copy_files=("model.int8.onnx", "tokens.txt"),
    hf_repo=_SENSEVOICE_HF_REPO,
    hf_files=("model.int8.onnx", "tokens.txt"),
)
_offline_tts_manager = _ModelArchiveManager(
    display_name="zh_CN-huayan-medium",
    archive_name=_OFFLINE_TTS_ARCHIVE,
    default_urls=_OFFLINE_TTS_DOWNLOAD_URLS,
    ready_check=is_offline_tts_ready,
    hf_repo=_OFFLINE_TTS_HF_REPO,
    hf_files=("zh_CN-huayan-medium.onnx", "zh_CN-huayan-medium.onnx.json", "tokens.txt"),
    hf_dirs=("espeak-ng-data",),
)

_TTS_CACHE_MAX = 4
_tts_cache_lock = threading.Lock()
_tts_cache: OrderedDict[tuple[str, int], object] = OrderedDict()
_asr_lock = threading.Lock()
_asr_recognizer: tuple[str, object] | None = None


def get_builtin_edge_voice(model_id: str) -> BuiltinEdgeVoice | None:
    return _EDGE_VOICE_BY_ID.get(model_id)


def is_local_onnx_voice(model_id: str) -> bool:
    return model_id == LOCAL_ONNX_TTS_MODEL_ID


def ensure_sensevoice_model_downloaded(
    model_dir: Path,
    *,
    urls: tuple[str, ...] | None = None,
) -> bool:
    return _sensevoice_manager.ensure_downloaded(model_dir, urls=urls)


def ensure_offline_tts_model_downloaded(
    model_dir: Path,
    *,
    urls: tuple[str, ...] | None = None,
) -> bool:
    return _offline_tts_manager.ensure_downloaded(model_dir, urls=urls)


async def warmup_sensevoice_model(model_dir: Path) -> None:
    """应用启动后台非阻塞预热：缺失时自动下载 SenseVoiceSmall，绝不阻塞部署与启动。"""
    if is_sensevoice_ready(model_dir):
        return
    await asyncio.to_thread(ensure_sensevoice_model_downloaded, model_dir)


async def warmup_offline_tts_model(model_dir: Path) -> None:
    """应用启动后台非阻塞预热：缺失时自动下载纯离线中文兜底 TTS 模型。"""
    if is_offline_tts_ready(model_dir):
        return
    await asyncio.to_thread(ensure_offline_tts_model_downloaded, model_dir)


def _decode_wav_mono_float32(audio_bytes: bytes) -> tuple[list[float], int]:
    """将客户端上传的 WAV 字节解码为单声道 float32 采样列表与采样率。"""
    try:
        import numpy as np
    except ImportError as exc:  # pragma: no cover
        raise SpeechProviderError("后端缺少 numpy 依赖，无法解码本地音频") from exc

    try:
        with wave.open(io.BytesIO(audio_bytes), "rb") as wav:
            channels = wav.getnchannels()
            sample_width = wav.getsampwidth()
            sample_rate = wav.getframerate()
            raw_frames = wav.readframes(wav.getnframes())
    except wave.Error as exc:
        raise SpeechInputError("请上传有效的 WAV 音频文件") from exc

    if sample_width != 2 or not raw_frames or sample_rate <= 0:
        raise SpeechInputError("本地语音识别仅支持 16-bit PCM WAV 音频")

    samples = np.frombuffer(raw_frames, dtype=np.int16).astype(np.float32) / 32768.0
    if channels > 1:
        samples = samples.reshape(-1, channels).mean(axis=1)
    return samples.tolist(), sample_rate


def _encode_wav_pcm16(samples: list[float] | object, sample_rate: int) -> bytes:
    """将 float32 波形编码为标准 16-bit 单声道 WAV 字节，便于浏览器原生播放。"""
    try:
        import numpy as np
    except ImportError as exc:  # pragma: no cover
        raise SpeechProviderError("后端缺少 numpy 依赖，无法编码本地音频") from exc

    arr = np.asarray(samples, dtype=np.float32)
    clipped = np.clip(arr, -1.0, 1.0)
    pcm16 = (clipped * 32767.0).astype(np.int16)
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(sample_rate)
        wav.writeframes(pcm16.tobytes())
    return buf.getvalue()


def _find_sensevoice_files(model_dir: Path) -> tuple[Path, Path]:
    if not is_sensevoice_ready(model_dir):
        _sensevoice_manager.schedule_background_download(model_dir)
        raise SpeechProviderError("语音识别模型正在后台下载中，请稍候片刻再试")
    onnx_candidates = [
        model_dir / "model.int8.onnx",
        model_dir / "model.onnx",
        *sorted(model_dir.glob("*.onnx")),
    ]
    model_file = next(p for p in onnx_candidates if p.is_file())
    tokens_file = model_dir / "tokens.txt"
    return model_file, tokens_file


def _load_sensevoice_recognizer(model_dir: Path, num_threads: int) -> object:
    global _asr_recognizer
    cache_key = str(model_dir.resolve())
    with _asr_lock:
        if _asr_recognizer is not None and _asr_recognizer[0] == cache_key:
            return _asr_recognizer[1]
        try:
            import sherpa_onnx
        except ImportError as exc:
            raise SpeechProviderError("后端尚未安装 sherpa-onnx，请执行 pip install sherpa-onnx") from exc

        model_file, tokens_file = _find_sensevoice_files(model_dir)
        recognizer = sherpa_onnx.OfflineRecognizer.from_sense_voice(
            model=str(model_file),
            tokens=str(tokens_file),
            num_threads=num_threads,
            use_itn=True,
            debug=False,
        )
        _asr_recognizer = (cache_key, recognizer)
        logger.info("已加载本地 SenseVoiceSmall 语音识别模型", model_file=str(model_file))
        return recognizer


async def transcribe_local_sensevoice(model_dir: Path, audio_bytes: bytes, *, num_threads: int = 2) -> str:
    """使用 sherpa-onnx + SenseVoiceSmall 在本地 CPU 离线转写 WAV 音频。"""
    def _run() -> str:
        samples, sample_rate = _decode_wav_mono_float32(audio_bytes)
        recognizer = _load_sensevoice_recognizer(model_dir, num_threads)
        stream = recognizer.create_stream()  # type: ignore[attr-defined]
        stream.accept_waveform(sample_rate, samples)
        recognizer.decode_stream(stream)  # type: ignore[attr-defined]
        return str(getattr(stream.result, "text", "") or "").strip()

    return await asyncio.to_thread(_run)


def _edge_rate_from_speed(speed: float) -> str:
    pct = round((speed - 1.0) * 100)
    return f"{pct:+d}%"


async def synthesize_edge_tts(
    voice_name: str,
    text: str,
    *,
    speed: float = 1.0,
) -> AsyncGenerator[bytes, None]:
    """使用免费 edge-tts 流式合成 MP3 音频，无需 API Key 与本地 GPU。"""
    try:
        import edge_tts
    except ImportError as exc:
        raise SpeechProviderError("后端尚未安装 edge-tts，请执行 pip install edge-tts") from exc

    try:
        communicate = edge_tts.Communicate(text=text, voice=voice_name, rate=_edge_rate_from_speed(speed))
        async for chunk in communicate.stream():
            if chunk.get("type") == "audio" and chunk.get("data"):
                yield bytes(chunk["data"])
    except Exception as exc:  # noqa: BLE001
        raise SpeechProviderError(f"语音合成失败：{exc}") from exc


def find_onnx_voice_assets(voice_dir: Path) -> tuple[Path, Path, Path | None]:
    """定位本地音色包中的 .onnx 模型、tokens.txt 以及可选的 espeak-ng-data 目录。"""
    onnx_files = sorted(voice_dir.rglob("*.onnx"))
    tokens_files = sorted(voice_dir.rglob("tokens.txt"))
    if not onnx_files:
        raise SpeechInputError("音色包中未找到 .onnx 模型文件")
    if not tokens_files:
        raise SpeechInputError("音色包中未找到 tokens.txt 词表文件")
    espeak_dirs = [p for p in voice_dir.rglob("espeak-ng-data") if p.is_dir()]
    return onnx_files[0], tokens_files[0], (espeak_dirs[0] if espeak_dirs else None)


def extract_onnx_voice_zip(zip_bytes: bytes, target_dir: Path) -> tuple[Path, Path, Path | None]:
    """安全校验并解压用户上传的 .onnx 音色模型压缩包，防 Zip Slip 路径穿越。"""
    try:
        zf = zipfile.ZipFile(io.BytesIO(zip_bytes))
    except zipfile.BadZipFile as exc:
        raise SpeechInputError("请上传有效的 .zip 音色模型包") from exc

    with zf:
        infos = [info for info in zf.infolist() if not info.is_dir()]
        if not infos:
            raise SpeechInputError("上传的音色模型包为空")
        resolved_root = target_dir.resolve()
        target_dir.mkdir(parents=True, exist_ok=True)
        try:
            for info in infos:
                parts = Path(info.filename).parts
                if not parts or any(part in ("..", "") for part in parts) or parts[0] == "__MACOSX":
                    continue
                if Path(info.filename).is_absolute():
                    raise SpeechInputError("音色包包含非法绝对路径")
                dest = (resolved_root / Path(*parts)).resolve()
                if resolved_root not in dest.parents and dest != resolved_root:
                    raise SpeechInputError("音色包包含非法穿越路径")
                dest.parent.mkdir(parents=True, exist_ok=True)
                with zf.open(info, "r") as src, dest.open("wb") as dst:
                    shutil.copyfileobj(src, dst)
            return find_onnx_voice_assets(target_dir)
        except Exception:
            shutil.rmtree(target_dir, ignore_errors=True)
            raise


def pack_onnx_voice_zip(voice_dir: Path) -> bytes:
    """将本地音色包目录打包为可下载的 .zip 文件。"""
    if not voice_dir.is_dir():
        raise SpeechProviderError("本地音色模型文件已丢失")
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file_path in sorted(voice_dir.rglob("*")):
            if file_path.is_file():
                zf.write(file_path, arcname=file_path.relative_to(voice_dir).as_posix())
    return buf.getvalue()


def remove_onnx_voice_dir(voice_dir: Path) -> None:
    """清理本地音色包目录并同步失效缓存。"""
    key_prefix = str(voice_dir.resolve())
    with _tts_cache_lock:
        for key in [k for k in _tts_cache if k[0] == key_prefix]:
            _tts_cache.pop(key, None)
    shutil.rmtree(voice_dir, ignore_errors=True)


def _load_local_onnx_tts(
    voice_dir: Path,
    num_threads: int,
    *,
    is_builtin_huayan: bool = False,
) -> object:
    if not is_offline_tts_ready(voice_dir):
        if is_builtin_huayan:
            _offline_tts_manager.schedule_background_download(voice_dir)
            raise SpeechProviderError("华研语音模型正在后台下载中，请稍候片刻再试")
        raise SpeechProviderError("该音色模型文件已缺失，请重新导入")
    onnx_file, tokens_file, espeak_dir = find_onnx_voice_assets(voice_dir)
    cache_key = (str(voice_dir.resolve()), onnx_file.stat().st_mtime_ns)
    with _tts_cache_lock:
        cached = _tts_cache.get(cache_key)
        if cached is not None:
            _tts_cache.move_to_end(cache_key)
            return cached
        try:
            import sherpa_onnx
        except ImportError as exc:
            raise SpeechProviderError("后端尚未安装 sherpa-onnx，请执行 pip install sherpa-onnx") from exc

        vits_cfg = sherpa_onnx.OfflineTtsVitsModelConfig(
            model=str(onnx_file),
            tokens=str(tokens_file),
            data_dir=str(espeak_dir) if espeak_dir is not None else "",
        )
        tts_cfg = sherpa_onnx.OfflineTtsConfig(
            model=sherpa_onnx.OfflineTtsModelConfig(
                vits=vits_cfg,
                num_threads=num_threads,
                provider="cpu",
            ),
            max_num_sentences=1,
        )
        engine = sherpa_onnx.OfflineTts(tts_cfg)
        _tts_cache[cache_key] = engine
        while len(_tts_cache) > _TTS_CACHE_MAX:
            _tts_cache.popitem(last=False)
        logger.info("已加载本地 ONNX 语音合成模型", model_file=str(onnx_file))
        return engine


async def synthesize_local_onnx_wav(
    voice_dir: Path,
    text: str,
    *,
    num_threads: int = 2,
    speed: float = 1.0,
    is_builtin_huayan: bool = False,
) -> AsyncGenerator[bytes, None]:
    """使用本地 sherpa-onnx OfflineTts 合成 WAV 音频字节，支持语速调节（0.8x~1.4x）。"""
    def _run() -> bytes:
        engine = _load_local_onnx_tts(voice_dir, num_threads, is_builtin_huayan=is_builtin_huayan)
        audio = engine.generate(text, sid=0, speed=speed)  # type: ignore[attr-defined]
        samples = getattr(audio, "samples", None)
        sample_rate = int(getattr(audio, "sample_rate", 22050))
        if not samples:
            raise SpeechProviderError("语音模型未产出音频，请重试")
        return _encode_wav_pcm16(samples, sample_rate)

    wav_bytes = await asyncio.to_thread(_run)
    chunk_size = 64 * 1024
    for offset in range(0, len(wav_bytes), chunk_size):
        yield wav_bytes[offset:offset + chunk_size]
