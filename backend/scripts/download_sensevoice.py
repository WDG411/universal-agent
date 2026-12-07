#!/usr/bin/env python3
"""手动触发下载官方 SenseVoiceSmall 离线语音识别模型（正常部署后应用启动时也会自动后台下载）。"""

from __future__ import annotations

from pathlib import Path
import sys

BACKEND_ROOT = Path(__file__).resolve().parents[1]
if str(BACKEND_ROOT) not in sys.path:
    sys.path.insert(0, str(BACKEND_ROOT))

from app.core.config import settings
from app.infra.speech import ensure_sensevoice_model_downloaded


def main() -> None:
    target_dir = settings.voice.sensevoice_path
    ok = ensure_sensevoice_model_downloaded(target_dir)
    if not ok:
        raise SystemExit(f"下载失败，请检查网络后重试：{target_dir}")
    print(f"SenseVoiceSmall 已就绪：{target_dir}")


if __name__ == "__main__":
    main()
