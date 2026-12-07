#!/usr/bin/env python3
"""一键下载官方 SenseVoiceSmall (sherpa-onnx int8) 离线语音识别模型到 backend/data/voice/models/sensevoice-small。"""

from __future__ import annotations

from pathlib import Path
import shutil
import tarfile
import tempfile
import urllib.request

MODEL_ARCHIVE_NAME = "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17.tar.bz2"
DOWNLOAD_URLS = (
    f"https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/{MODEL_ARCHIVE_NAME}",
    f"https://hf-mirror.com/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/{MODEL_ARCHIVE_NAME}",
)


def main() -> None:
    backend_root = Path(__file__).resolve().parents[1]
    target_dir = backend_root / "data" / "voice" / "models" / "sensevoice-small"
    if (target_dir / "model.int8.onnx").is_file() and (target_dir / "tokens.txt").is_file():
        print(f"SenseVoiceSmall 已存在：{target_dir}")
        return

    target_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        archive_path = Path(tmp) / MODEL_ARCHIVE_NAME
        downloaded = False
        for url in DOWNLOAD_URLS:
            print(f"正在下载 SenseVoiceSmall：{url}")
            try:
                req = urllib.request.Request(url, headers={"User-Agent": "agent-react-downloader/1.0"})
                with urllib.request.urlopen(req, timeout=120) as resp, archive_path.open("wb") as out:
                    shutil.copyfileobj(resp, out)
                downloaded = True
                break
            except Exception as exc:
                print(f"下载失败，尝试下一个镜像：{exc}")
        if not downloaded:
            raise SystemExit("所有下载地址均失败，请检查网络或代理设置后重试。")

        print("正在解压模型文件...")
        with tarfile.open(archive_path, "r:bz2") as tar:
            tar.extractall(path=tmp)

        extracted_dirs = [p for p in Path(tmp).iterdir() if p.is_dir()]
        if not extracted_dirs:
            raise SystemExit("压缩包内未找到模型目录。")
        src_dir = extracted_dirs[0]
        for name in ("model.int8.onnx", "tokens.txt"):
            src = src_dir / name
            if src.is_file():
                shutil.copy2(src, target_dir / name)

    print(f"下载完成：{target_dir}")


if __name__ == "__main__":
    main()
