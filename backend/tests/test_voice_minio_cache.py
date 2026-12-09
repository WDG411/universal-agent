"""验证系统语音模型 MinIO 归档回源、XDG 默认缓存路径及 GC 豁免。"""

from __future__ import annotations

from pathlib import Path

import pytest

from app.core.config import VoiceSettings
from app.infra.speech.archive_manager import _ModelArchiveManager, is_sensevoice_ready


def test_voice_storage_defaults_to_xdg_cache_dir(monkeypatch: pytest.MonkeyPatch, tmp_path: Path):
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "xdg-cache"))
    monkeypatch.delenv("VOICE_STORAGE_DIR", raising=False)
    cfg = VoiceSettings(VOICE_STORAGE_DIR="")
    assert cfg.storage_path == tmp_path / "xdg-cache" / "agent-react" / "voice"
    assert cfg.sensevoice_path == tmp_path / "xdg-cache" / "agent-react" / "voice" / "models" / "sensevoice-small"


def test_archive_manager_restores_from_minio_first_and_skips_upstream(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
):
    bucket_files = {
        "minio://voice-models/system/sensevoice-small/model.int8.onnx": b"ONNX-DATA",
        "minio://voice-models/system/sensevoice-small/tokens.txt": b"0 <blk>\n",
    }

    class FakeStore:
        def _exists_sync(self, uri: str) -> bool:
            return uri in bucket_files

        def _download_to_sync(self, uri: str, dest: Path) -> None:
            dest.write_bytes(bucket_files[uri])

    monkeypatch.setattr("app.infra.object_storage.get_object_storage", lambda: FakeStore())

    mgr = _ModelArchiveManager(
        display_name="SenseVoiceSmall",
        archive_name="sv.tar.bz2",
        default_urls=(),
        ready_check=is_sensevoice_ready,
        copy_files=("model.int8.onnx", "tokens.txt"),
        hf_repo="should-not-be-called",
        hf_files=("model.int8.onnx", "tokens.txt"),
        minio_prefix="system/sensevoice-small",
    )
    monkeypatch.setattr(_ModelArchiveManager, "_fetch_hf_repo", lambda _self, _d: (_ for _ in ()).throw(AssertionError("should not hit hf")))

    target = tmp_path / "cache-sv"
    assert mgr.ensure_downloaded(target) is True
    assert (target / "model.int8.onnx").read_bytes() == b"ONNX-DATA"
    assert (target / "tokens.txt").read_bytes() == b"0 <blk>\n"


def test_archive_manager_uploads_to_minio_after_upstream_fetch(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
):
    uploaded: dict[tuple[str, str], bytes] = {}

    class FakeStore:
        def _exists_sync(self, _uri: str) -> bool:
            return False

        def _put_file_sync(self, bucket: str, object_key: str, local_path: Path, _content_type: str) -> str:
            uploaded[(bucket, object_key)] = local_path.read_bytes()
            return f"minio://{bucket}/{object_key}"

    monkeypatch.setattr("app.infra.object_storage.get_object_storage", lambda: FakeStore())

    mgr = _ModelArchiveManager(
        display_name="SenseVoiceSmall",
        archive_name="sv.tar.bz2",
        default_urls=(),
        ready_check=is_sensevoice_ready,
        copy_files=("model.int8.onnx", "tokens.txt"),
        hf_repo="mock-repo",
        hf_files=("model.int8.onnx", "tokens.txt"),
        minio_prefix="system/sensevoice-small",
    )

    def fake_hf(_self, stage_dir: Path) -> bool:
        stage_dir.mkdir(parents=True, exist_ok=True)
        (stage_dir / "model.int8.onnx").write_bytes(b"UPSTREAM-ONNX")
        (stage_dir / "tokens.txt").write_bytes(b"0 <blk>\n")
        return True

    monkeypatch.setattr(_ModelArchiveManager, "_fetch_hf_repo", fake_hf)

    target = tmp_path / "cache-sv2"
    assert mgr.ensure_downloaded(target) is True
    assert uploaded[("voice-models", "system/sensevoice-small/model.int8.onnx")] == b"UPSTREAM-ONNX"
    assert uploaded[("voice-models", "system/sensevoice-small/tokens.txt")] == b"0 <blk>\n"
