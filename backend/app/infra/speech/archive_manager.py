"""本地语音模型归档管理器：权威资产存 MinIO，优先从 MinIO 秒级回源至本地可重建缓存，缺失时回退 hf-mirror/GitHub 下载并回写 MinIO。"""

from __future__ import annotations

import asyncio
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import shutil
import tarfile
import tempfile
import threading
import urllib.parse
import urllib.request
import zipfile

from app.core.config import settings
from app.core.logging import get_logger

logger = get_logger(__name__)

_HF_MIRROR_BASE = "https://hf-mirror.com"
_DOWNLOAD_HEADERS = {"User-Agent": "agent-react-downloader/1.0"}

_SENSEVOICE_HF_REPO = "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17"
_SENSEVOICE_ARCHIVE = "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17.tar.bz2"
_SENSEVOICE_DOWNLOAD_URLS = (
    f"https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/{_SENSEVOICE_ARCHIVE}",
)
_SENSEVOICE_ZIP_LOCK = threading.Lock()

_SILERO_VAD_HF_REPO = "csukuangfj/vad"
_SILERO_VAD_FILENAME = "silero_vad.onnx"
_SILERO_VAD_DOWNLOAD_URLS = (
    f"https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/{_SILERO_VAD_FILENAME}",
)


@dataclass(slots=True)
class _ModelArchiveManager:
    """统一管理本地语音模型的单飞下载、原子落盘与按需后台重试。"""

    display_name: str
    archive_name: str
    default_urls: tuple[str, ...]
    ready_check: Callable[[Path], bool]
    copy_files: tuple[str, ...] | None = None
    hf_repo: str | None = None
    hf_files: tuple[str, ...] = ()
    hf_dirs: tuple[str, ...] = ()
    minio_prefix: str | None = None
    minio_archive_name: str | None = None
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

    def _extract_tar_bz2(self, archive_path: Path, extract_root: Path) -> Path | None:
        extract_root.mkdir(parents=True, exist_ok=True)
        with tarfile.open(archive_path, "r:bz2") as tar:
            if hasattr(tarfile, "data_filter"):
                tar.extractall(path=extract_root, filter="data")
            else:
                tar.extractall(path=extract_root)
        extracted_dirs = [p for p in extract_root.iterdir() if p.is_dir()]
        if not extracted_dirs:
            logger.warning("语音模型压缩包结构异常，未找到模型目录", model=self.display_name)
            return None
        return extracted_dirs[0]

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
            tmp_root = Path(settings.voice.tmp_path)
            tmp_root.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(prefix="voice_model_", dir=tmp_root) as tmp:
                tmp_path = Path(tmp)
                staged_dir: Path | None = None
                downloaded_archive: Path | None = None

                from_minio = False
                if urls is None and self.minio_prefix:
                    minio_stage = tmp_path / "minio_stage"
                    if self.minio_archive_name:
                        minio_archive = tmp_path / self.minio_archive_name
                        if self._fetch_archive_from_minio(minio_archive):
                            staged_dir = self._extract_tar_bz2(minio_archive, minio_stage)
                            from_minio = staged_dir is not None
                    elif self._fetch_from_minio(minio_stage):
                        staged_dir = minio_stage
                        from_minio = True

                if staged_dir is None and urls is None and self.hf_repo:
                    hf_stage = tmp_path / "hf_stage"
                    if self._fetch_hf_repo(hf_stage):
                        staged_dir = hf_stage

                if staged_dir is None:
                    resolved_urls = self.default_urls if urls is None else urls
                    archive_path = tmp_path / self.archive_name
                    if not resolved_urls or not self._fetch_archive(archive_path, resolved_urls):
                        logger.warning("本地语音模型自动下载失败", model=self.display_name)
                        return False
                    downloaded_archive = archive_path
                    if self.archive_name.endswith(".tar.bz2"):
                        staged_dir = self._extract_tar_bz2(archive_path, tmp_path / "extract")
                        if staged_dir is None:
                            return False
                    else:
                        raw_stage = tmp_path / "raw_stage"
                        raw_stage.mkdir(parents=True, exist_ok=True)
                        shutil.copy2(archive_path, raw_stage / self.archive_name)
                        staged_dir = raw_stage

                self._commit_files(staged_dir, model_dir)

                ready = self.ready_check(model_dir)
                if ready:
                    if not from_minio and urls is None and self.minio_prefix:
                        if self.minio_archive_name and downloaded_archive is not None:
                            self._upload_archive_to_minio(downloaded_archive)
                        else:
                            self._upload_to_minio(model_dir)
                    logger.info(
                        "本地语音模型已自动就绪",
                        model=self.display_name,
                        model_dir=str(model_dir),
                        source="minio" if from_minio else "upstream",
                    )
                return ready
        except Exception:  # noqa: BLE001
            logger.warning("本地语音模型自动下载流程异常", model=self.display_name, exc_info=True)
            return False
        finally:
            self._downloading = False
            self._lock.release()

    def _minio_files(self) -> tuple[str, ...]:
        if self.copy_files:
            return self.copy_files
        return self.hf_files

    def _fetch_archive_from_minio(self, dest_archive: Path) -> bool:
        if not self.minio_prefix or not self.minio_archive_name:
            return False
        try:
            from app.core.config import settings
            from app.infra.object_storage import MINIO_SCHEME, get_object_storage

            store = get_object_storage()
            bucket = settings.minio.voice_bucket
            uri = f"{MINIO_SCHEME}{bucket}/{self.minio_prefix}/{self.minio_archive_name}"
            if not store._exists_sync(uri):
                return False
            dest_archive.parent.mkdir(parents=True, exist_ok=True)
            store._download_to_sync(uri, dest_archive)
            logger.info("已从 MinIO 回源系统语音模型压缩包", model=self.display_name, prefix=self.minio_prefix)
            return True
        except Exception as exc:  # noqa: BLE001
            logger.warning("从 MinIO 回源系统语音压缩包失败，将回退至公网下载", model=self.display_name, reason=str(exc))
            return False

    def _upload_archive_to_minio(self, archive_path: Path) -> None:
        if not self.minio_prefix or not self.minio_archive_name or not archive_path.is_file():
            return
        try:
            from app.core.config import settings
            from app.infra.object_storage import get_object_storage

            store = get_object_storage()
            bucket = settings.minio.voice_bucket
            object_key = f"{self.minio_prefix}/{self.minio_archive_name}"
            store._put_file_sync(bucket, object_key, archive_path, "application/x-bzip2")
            logger.info("已将系统语音模型压缩包归档写入 MinIO", model=self.display_name, prefix=self.minio_prefix)
        except Exception as exc:  # noqa: BLE001
            logger.warning("系统语音模型压缩包回写 MinIO 失败（不影响本地缓存使用）", model=self.display_name, reason=str(exc))

    def _fetch_from_minio(self, stage_dir: Path) -> bool:
        if not self.minio_prefix:
            return False
        filenames = self._minio_files()
        if not filenames:
            return False
        try:
            from app.core.config import settings
            from app.infra.object_storage import MINIO_SCHEME, get_object_storage

            store = get_object_storage()
            bucket = settings.minio.voice_bucket
            stage_dir.mkdir(parents=True, exist_ok=True)
            for name in filenames:
                uri = f"{MINIO_SCHEME}{bucket}/{self.minio_prefix}/{name}"
                if not store._exists_sync(uri):
                    return False
            for name in filenames:
                uri = f"{MINIO_SCHEME}{bucket}/{self.minio_prefix}/{name}"
                dest = stage_dir / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                store._download_to_sync(uri, dest)
            logger.info("已从 MinIO 回源系统语音模型至运行期缓存", model=self.display_name, prefix=self.minio_prefix)
            return True
        except Exception as exc:  # noqa: BLE001
            logger.warning("从 MinIO 回源系统语音模型失败，将回退至公网下载", model=self.display_name, reason=str(exc))
            return False

    def _upload_to_minio(self, model_dir: Path) -> None:
        if not self.minio_prefix:
            return
        filenames = self._minio_files()
        if not filenames:
            return
        try:
            from app.core.config import settings
            from app.infra.object_storage import get_object_storage

            store = get_object_storage()
            bucket = settings.minio.voice_bucket
            for name in filenames:
                src = model_dir / name
                if not src.is_file():
                    continue
                object_key = f"{self.minio_prefix}/{name}"
                store._put_file_sync(bucket, object_key, src, "application/octet-stream")
            logger.info("已将系统语音模型归档写入 MinIO", model=self.display_name, prefix=self.minio_prefix)
        except Exception as exc:  # noqa: BLE001
            logger.warning("系统语音模型回写 MinIO 失败（不影响本地缓存使用）", model=self.display_name, reason=str(exc))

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
                with urllib.request.urlopen(req, timeout=300) as resp, archive_path.open("wb") as out:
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
    """检查自有 ONNX 音色目录是否包含 .onnx 与 tokens.txt（兼容 Piper VITS / Matcha）。"""
    if not model_dir.is_dir():
        return False
    return any(p.is_file() for p in model_dir.rglob("*.onnx")) and any(
        p.is_file() for p in model_dir.rglob("tokens.txt")
    )


def collect_sensevoice_assets(model_dir: Path) -> list[Path]:
    """收集端侧离线识别所需的 SenseVoiceSmall 权重与词表文件。"""
    if not is_sensevoice_ready(model_dir):
        return []
    assets: list[Path] = []
    for name in ("model.int8.onnx", "model.onnx"):
        candidate = model_dir / name
        if candidate.is_file():
            assets.append(candidate)
            break
    tokens = model_dir / "tokens.txt"
    if tokens.is_file():
        assets.append(tokens)
    return assets


def inspect_sensevoice_assets(model_dir: Path) -> dict[str, object]:
    """返回端侧 SenseVoiceSmall 离线模型元信息。"""
    assets = collect_sensevoice_assets(model_dir)
    size_bytes = sum(p.stat().st_size for p in assets) if assets else 0
    return {
        "id": "local:sensevoice-small",
        "ready": len(assets) >= 2,
        "size_bytes": size_bytes,
        "files": [p.name for p in assets],
    }


def get_or_build_sensevoice_zip(assets: list[Path], *, cache_dir: Path | None = None) -> Path:
    """在磁盘缓存目录预构建并复用 SenseVoiceSmall ZIP，避免重复打包撑爆 /tmp tmpfs。"""
    resolved_cache_dir = cache_dir if cache_dir is not None else Path(settings.voice.tmp_path)
    resolved_cache_dir.mkdir(parents=True, exist_ok=True)
    cached_zip = resolved_cache_dir / "sensevoice-small.zip"
    latest_asset_mtime = max((p.stat().st_mtime for p in assets), default=0.0)

    with _SENSEVOICE_ZIP_LOCK:
        if cached_zip.is_file():
            try:
                if cached_zip.stat().st_mtime >= latest_asset_mtime and cached_zip.stat().st_size > 0:
                    return cached_zip
            except OSError:
                pass
        fd, tmp_name = tempfile.mkstemp(prefix="sensevoice_mobile_", suffix=".zip", dir=resolved_cache_dir)
        os.close(fd)
        tmp_archive = Path(tmp_name)
        try:
            # ONNX 权重本身已高度压缩，使用 ZIP_STORED 避免 CPU 重复压缩开销
            with zipfile.ZipFile(tmp_archive, mode="w", compression=zipfile.ZIP_STORED) as zf:
                for asset in assets:
                    zf.write(asset, arcname=asset.name)
            os.replace(tmp_archive, cached_zip)
        except Exception:
            tmp_archive.unlink(missing_ok=True)
            raise
        return cached_zip


_sensevoice_manager = _ModelArchiveManager(
    display_name="SenseVoiceSmall",
    archive_name=_SENSEVOICE_ARCHIVE,
    default_urls=_SENSEVOICE_DOWNLOAD_URLS,
    ready_check=is_sensevoice_ready,
    copy_files=("model.int8.onnx", "tokens.txt"),
    hf_repo=_SENSEVOICE_HF_REPO,
    hf_files=("model.int8.onnx", "tokens.txt"),
    minio_prefix="system/sensevoice-small",
)


def ensure_sensevoice_model_downloaded(
    model_dir: Path,
    *,
    urls: tuple[str, ...] | None = None,
) -> bool:
    return _sensevoice_manager.ensure_downloaded(model_dir, urls=urls)


async def warmup_sensevoice_model(model_dir: Path, *, num_threads: int = 2) -> None:
    """应用启动后台非阻塞真预热：缺失时先下载，就绪后立即将 OfflineRecognizer 加载进内存消除首轮冷启动。"""
    if not is_sensevoice_ready(model_dir):
        await asyncio.to_thread(ensure_sensevoice_model_downloaded, model_dir)
    if not is_sensevoice_ready(model_dir):
        return
    try:
        from .providers.sherpa_onnx import _load_sensevoice_recognizer
        await asyncio.to_thread(_load_sensevoice_recognizer, model_dir, num_threads)
    except Exception as exc:  # noqa: BLE001
        logger.warning("SenseVoiceSmall OfflineRecognizer 后台预热失败", model_dir=str(model_dir), reason=str(exc))


_STREAMING_ZIPFORMER_ZIP_LOCK = threading.Lock()


def collect_streaming_zipformer_assets(model_dir: Path) -> list[Path]:
    """收集端侧 Streaming Zipformer 所需的 encoder/decoder/joiner/tokens 文件。"""
    if not model_dir.is_dir():
        return []

    def _pick(prefix: str) -> Path | None:
        int8 = sorted(model_dir.rglob(f"{prefix}*.int8.onnx"))
        if int8:
            return int8[0]
        fp32 = sorted(p for p in model_dir.rglob(f"{prefix}*.onnx") if ".int8." not in p.name)
        return fp32[0] if fp32 else None

    encoder = _pick("encoder")
    decoder = _pick("decoder")
    joiner = _pick("joiner")
    tokens = next(iter(sorted(model_dir.rglob("tokens.txt"))), None)
    if not (encoder and decoder and joiner and tokens):
        return []
    return [encoder, decoder, joiner, tokens]


def get_or_build_streaming_zipformer_zip(assets: list[Path], *, cache_dir: Path | None = None) -> Path:
    """在磁盘缓存目录预构建并复用 Streaming Zipformer ZIP（ZIP_STORED）。"""
    resolved_cache_dir = cache_dir if cache_dir is not None else Path(settings.voice.tmp_path)
    resolved_cache_dir.mkdir(parents=True, exist_ok=True)
    cached_zip = resolved_cache_dir / "streaming-zipformer.zip"
    latest_asset_mtime = max((p.stat().st_mtime for p in assets), default=0.0)

    with _STREAMING_ZIPFORMER_ZIP_LOCK:
        if cached_zip.is_file():
            try:
                if cached_zip.stat().st_mtime >= latest_asset_mtime and cached_zip.stat().st_size > 0:
                    return cached_zip
            except OSError:
                pass
        fd, tmp_name = tempfile.mkstemp(prefix="zipformer_mobile_", suffix=".zip", dir=resolved_cache_dir)
        os.close(fd)
        tmp_archive = Path(tmp_name)
        try:
            with zipfile.ZipFile(tmp_archive, mode="w", compression=zipfile.ZIP_STORED) as zf:
                for asset in assets:
                    zf.write(asset, arcname=asset.name)
            os.replace(tmp_archive, cached_zip)
        except Exception:
            tmp_archive.unlink(missing_ok=True)
            raise
        return cached_zip


def is_silero_vad_ready(model_dir: Path) -> bool:
    """检查 Silero VAD 神经网络模型 silero_vad.onnx 是否已就绪。"""
    return (model_dir / _SILERO_VAD_FILENAME).is_file()


_silero_vad_manager = _ModelArchiveManager(
    display_name="SileroVAD",
    archive_name=_SILERO_VAD_FILENAME,
    default_urls=_SILERO_VAD_DOWNLOAD_URLS,
    ready_check=is_silero_vad_ready,
    copy_files=(_SILERO_VAD_FILENAME,),
    hf_repo=_SILERO_VAD_HF_REPO,
    hf_files=(_SILERO_VAD_FILENAME,),
    minio_prefix="system/silero-vad",
)


def ensure_silero_vad_downloaded(
    model_dir: Path,
    *,
    urls: tuple[str, ...] | None = None,
) -> bool:
    return _silero_vad_manager.ensure_downloaded(model_dir, urls=urls)


async def warmup_silero_vad_model(model_dir: Path) -> None:
    """应用启动后台非阻塞预热：缺失时自动下载 Silero VAD 模型（~2MB）。"""
    if is_silero_vad_ready(model_dir):
        return
    await asyncio.to_thread(ensure_silero_vad_downloaded, model_dir)
