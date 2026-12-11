"""自有 ONNX / GPT-SoVITS 音色模型包安全校验、防 Zip Slip 与防 Zip Bomb 流式解压及打包工具。"""

from __future__ import annotations

import io
from pathlib import Path
import shutil
from typing import BinaryIO
import zipfile

from .audio_codec import SpeechInputError, SpeechProviderError

# 解压安全上限：防高压缩比 Zip Bomb 写爆磁盘（兼容 Piper VITS、Matcha-TTS 与 Kokoro FP32 音色包）
MAX_ONNX_UNCOMPRESSED_BYTES = 768 * 1024 * 1024
MAX_ONNX_SINGLE_FILE_BYTES = 450 * 1024 * 1024
MAX_ONNX_ARCHIVE_FILES = 2_000
_COPY_CHUNK_SIZE = 64 * 1024


def _iter_safe_entries(zf: zipfile.ZipFile, *, max_files: int) -> list[tuple[zipfile.ZipInfo, tuple[str, ...]]]:
    entries: list[tuple[zipfile.ZipInfo, tuple[str, ...]]] = []
    for info in zf.infolist():
        if info.is_dir():
            continue
        raw_path = Path(info.filename)
        parts = raw_path.parts
        if not parts or parts[0] == "__MACOSX":
            continue
        if raw_path.is_absolute():
            raise SpeechInputError("音色包包含非法绝对路径")
        if any(part in ("..", "") for part in parts):
            raise SpeechInputError("音色包包含非法穿越路径")
        entries.append((info, parts))
        if len(entries) > max_files:
            raise SpeechInputError(f"音色包文件数量超过上限（最多 {max_files} 个文件）")
    if not entries:
        raise SpeechInputError("上传的音色模型包为空")
    return entries


def extract_voice_zip(
    archive: bytes | Path | BinaryIO,
    target_dir: Path,
    *,
    max_uncompressed_bytes: int = MAX_ONNX_UNCOMPRESSED_BYTES,
    max_single_file_bytes: int = MAX_ONNX_SINGLE_FILE_BYTES,
    max_files: int = MAX_ONNX_ARCHIVE_FILES,
) -> Path:
    """通用安全流式解压任意已注册音色包（防 Zip Slip 路径穿越与 Zip Bomb 解压炸弹）。"""
    try:
        zf = zipfile.ZipFile(io.BytesIO(archive) if isinstance(archive, bytes) else archive)
    except zipfile.BadZipFile as exc:
        raise SpeechInputError("请上传有效的 .zip 音色模型包") from exc

    with zf:
        entries = _iter_safe_entries(zf, max_files=max_files)
        resolved_root = target_dir.resolve()
        target_dir.mkdir(parents=True, exist_ok=True)
        total_bytes = 0
        try:
            for info, parts in entries:
                dest = (resolved_root / Path(*parts)).resolve()
                if resolved_root not in dest.parents and dest != resolved_root:
                    raise SpeechInputError("音色包包含非法穿越路径")
                dest.parent.mkdir(parents=True, exist_ok=True)
                file_bytes = 0
                with zf.open(info, "r") as src, dest.open("wb") as dst:
                    while chunk := src.read(_COPY_CHUNK_SIZE):
                        file_bytes += len(chunk)
                        total_bytes += len(chunk)
                        if file_bytes > max_single_file_bytes:
                            raise SpeechInputError("音色包内单个文件解压体积超过安全上限")
                        if total_bytes > max_uncompressed_bytes:
                            raise SpeechInputError("音色包解压后总体积超过安全上限")
                        dst.write(chunk)
            return target_dir
        except Exception:
            shutil.rmtree(target_dir, ignore_errors=True)
            raise


def validate_onnx_voice_zip(
    zip_bytes: bytes,
    *,
    max_uncompressed_bytes: int = MAX_ONNX_UNCOMPRESSED_BYTES,
    max_single_file_bytes: int = MAX_ONNX_SINGLE_FILE_BYTES,
    max_files: int = MAX_ONNX_ARCHIVE_FILES,
) -> None:
    """在内存中流式校验 ONNX 音色压缩包完整性、路径安全、防解压炸弹及必需资产。"""
    try:
        zf = zipfile.ZipFile(io.BytesIO(zip_bytes))
    except zipfile.BadZipFile as exc:
        raise SpeechInputError("请上传有效的 .zip 音色模型包") from exc

    with zf:
        entries = _iter_safe_entries(zf, max_files=max_files)
        has_onnx = False
        has_tokens = False
        total_bytes = 0
        for info, parts in entries:
            filename = parts[-1]
            if filename.endswith(".onnx"):
                has_onnx = True
            elif filename == "tokens.txt":
                has_tokens = True

            file_bytes = 0
            try:
                with zf.open(info, "r") as src:
                    while chunk := src.read(_COPY_CHUNK_SIZE):
                        file_bytes += len(chunk)
                        total_bytes += len(chunk)
                        if file_bytes > max_single_file_bytes:
                            raise SpeechInputError("音色包内单个文件解压体积超过安全上限")
                        if total_bytes > max_uncompressed_bytes:
                            raise SpeechInputError("音色包解压后总体积超过安全上限")
            except zipfile.BadZipFile as exc:
                raise SpeechInputError("音色模型包已损坏，请重新打包后上传") from exc

        if not has_onnx:
            raise SpeechInputError("音色包中未找到 .onnx 模型文件")
        if not has_tokens:
            raise SpeechInputError("音色包中未找到 tokens.txt 词表文件")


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


def extract_onnx_voice_zip(
    zip_bytes: bytes,
    target_dir: Path,
    *,
    max_uncompressed_bytes: int = MAX_ONNX_UNCOMPRESSED_BYTES,
    max_single_file_bytes: int = MAX_ONNX_SINGLE_FILE_BYTES,
    max_files: int = MAX_ONNX_ARCHIVE_FILES,
) -> tuple[Path, Path, Path | None]:
    """安全校验并流式解压 .onnx 音色模型压缩包，防 Zip Slip 路径穿越与 Zip Bomb 解压炸弹。"""
    extract_voice_zip(
        zip_bytes,
        target_dir,
        max_uncompressed_bytes=max_uncompressed_bytes,
        max_single_file_bytes=max_single_file_bytes,
        max_files=max_files,
    )
    try:
        return find_onnx_voice_assets(target_dir)
    except Exception:
        shutil.rmtree(target_dir, ignore_errors=True)
        raise


def write_onnx_voice_zip(voice_dir: Path, destination: Path | BinaryIO) -> None:
    """将本地存量音色写入可下载的 ZIP。"""
    if not voice_dir.is_dir():
        raise SpeechProviderError("本地音色模型文件已丢失")
    with zipfile.ZipFile(destination, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for file_path in sorted(voice_dir.rglob("*")):
            if file_path.is_file():
                zf.write(file_path, arcname=file_path.relative_to(voice_dir).as_posix())


def pack_onnx_voice_zip(voice_dir: Path) -> bytes:
    buffer = io.BytesIO()
    write_onnx_voice_zip(voice_dir, buffer)
    return buffer.getvalue()
