"""验证多引擎自有音色包注册表（OCP）与 GPT-SoVITS MinIO 持久化、权重自动识别及多级降级链。"""

from __future__ import annotations

from contextlib import asynccontextmanager
import io
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock
from uuid import uuid4
import zipfile

from fastapi import FastAPI
from httpx import ASGITransport, AsyncClient
import pytest

from app.infra.object_storage import ObjectStorage, is_minio_uri
from app.infra.speech import (
    LOCAL_GPTSOVITS_TTS_MODEL_ID,
    LOCAL_ONNX_TTS_MODEL_ID,
    VOICE_PACKAGE_REGISTRY,
    SpeechInputError,
    SpeechProviderError,
    extract_voice_zip,
    find_gptsovits_voice_assets,
    is_gptsovits_dir_ready,
    is_self_owned_voice,
    reset_gptsovits_endpoint_state,
)
from app.modules.voice import router, service
from app.modules.voice.schemas import PlaybackRequest, VoiceProfileItem


def _make_zip(entries: dict[str, bytes]) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for name, data in entries.items():
            zf.writestr(name, data)
    return buf.getvalue()


class _FakeMinioError(Exception):
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


class _FakeMinioClient:
    def __init__(self) -> None:
        self.buckets: set[str] = set()
        self.objects: dict[tuple[str, str], bytes] = {}
        self.upload_streams: list[tuple[object, int]] = []
        self.downloaded_paths: list[Path] = []

    def bucket_exists(self, bucket: str) -> bool:
        return bucket in self.buckets

    def make_bucket(self, bucket: str) -> None:
        self.buckets.add(bucket)

    def put_object(
        self, bucket: str, key: str, data, length: int, content_type: str = "", num_parallel_uploads: int = 3,
    ) -> None:
        assert bucket in self.buckets
        self.upload_streams.append((data, num_parallel_uploads))
        self.objects[(bucket, key)] = data.read(length)

    def stat_object(self, bucket: str, key: str) -> dict:
        if (bucket, key) not in self.objects:
            raise _FakeMinioError("NoSuchKey")
        return {"size": len(self.objects[(bucket, key)])}

    def fget_object(self, bucket: str, key: str, dest_path: str) -> None:
        if (bucket, key) not in self.objects:
            raise _FakeMinioError("NoSuchKey")
        path = Path(dest_path)
        path.write_bytes(self.objects[(bucket, key)])
        self.downloaded_paths.append(path)

    def remove_object(self, bucket: str, key: str) -> None:
        self.objects.pop((bucket, key), None)


def test_package_registry_detects_onnx_and_gptsovits_and_rejects_invalid():
    onnx_zip = _make_zip({"voice.onnx": b"onnx", "tokens.txt": b"a 0\n"})
    detected_onnx = VOICE_PACKAGE_REGISTRY.inspect_and_validate(onnx_zip)
    assert detected_onnx.model_id == LOCAL_ONNX_TTS_MODEL_ID
    assert is_self_owned_voice(detected_onnx.model_id)

    gptsovits_zip = _make_zip({
        "v2/my_voice-e15.ckpt": b"ckpt-v2",
        "v2/my_voice_e8.pth": b"pth-v2",
        "v2Pro/my_voice-e15.ckpt": b"ckpt-v2pro",
        "v2Pro/my_voice_e8.pth": b"pth-v2pro",
        "refs/ref1.wav": b"RIFFwav",
        "refs/ref1.txt": "你好，这是参考音频文本。".encode("utf-8"),
    })
    detected_gs = VOICE_PACKAGE_REGISTRY.inspect_and_validate(gptsovits_zip)
    assert detected_gs.model_id == LOCAL_GPTSOVITS_TTS_MODEL_ID
    assert is_self_owned_voice(detected_gs.model_id)

    with pytest.raises(SpeechInputError, match=r"\.pth"):
        VOICE_PACKAGE_REGISTRY.inspect_and_validate(_make_zip({"only.ckpt": b"x"}))

    with pytest.raises(SpeechInputError, match="未识别的音色模型包格式"):
        VOICE_PACKAGE_REGISTRY.inspect_and_validate(_make_zip({"readme.txt": b"hello"}))


def test_find_gptsovits_voice_assets_prefers_v2pro_and_reads_sidecar_ref_text(tmp_path):
    gptsovits_zip = _make_zip({
        "v2/my_voice-e15.ckpt": b"ckpt-v2",
        "v2/my_voice_e8.pth": b"pth-v2",
        "v2Pro/my_voice-e15.ckpt": b"ckpt-v2pro",
        "v2Pro/my_voice_e8.pth": b"pth-v2pro",
        "refs/ref1.wav": b"RIFFwav",
        "refs/ref1.txt": "这是参考音频正文".encode("utf-8"),
        "samples/blind_sample_1.wav": b"RIFFsample",
    })
    target = extract_voice_zip(gptsovits_zip, tmp_path / "gs")
    assert is_gptsovits_dir_ready(target)
    assets = find_gptsovits_voice_assets(target)
    assert "v2Pro" in assets.gpt_weights.as_posix()
    assert "v2Pro" in assets.sovits_weights.as_posix()
    assert assets.ref_audio is not None and assets.ref_audio.name == "ref1.wav"
    assert assets.ref_text == "这是参考音频正文"
    assert assets.ref_lang == "zh"


@pytest.mark.asyncio
async def test_import_download_fallback_synthesize_and_delete_gptsovits_voice_in_minio(monkeypatch, tmp_path):
    reset_gptsovits_endpoint_state()
    stored_profiles = {}
    session = SimpleNamespace(commit=AsyncMock())
    fake_minio = _FakeMinioClient()
    storage = ObjectStorage(client=fake_minio)

    async def repo_add(user_id, model_id, name, upstream_voice_id, *, status="pending", voice_id=None):
        vid = voice_id or uuid4()
        item = SimpleNamespace(
            id=vid, user_id=user_id, model_id=model_id, name=name,
            upstream_voice_id=upstream_voice_id, status=status,
        )
        stored_profiles[vid] = item
        return item

    async def repo_get(user_id, voice_id):
        item = stored_profiles.get(voice_id)
        return item if item and item.user_id == user_id else None

    async def repo_delete(user_id, voice_id):
        item = stored_profiles.get(voice_id)
        if item and item.user_id == user_id:
            stored_profiles.pop(voice_id)
            return True
        return False

    repo = SimpleNamespace(
        add=AsyncMock(side_effect=repo_add),
        get_owned=AsyncMock(side_effect=repo_get),
        delete=AsyncMock(side_effect=repo_delete),
    )

    @asynccontextmanager
    async def open_session():
        yield session

    monkeypatch.setattr(service, "open_session", open_session)
    monkeypatch.setattr(service, "VoiceProfileRepository", Mock(return_value=repo))
    monkeypatch.setattr(service, "get_object_storage", lambda: storage)
    monkeypatch.setattr(service.settings.voice, "storage_dir", str(tmp_path))
    monkeypatch.setattr(service.settings.voice, "gptsovits_endpoints_raw", "http://127.0.0.1:19880")

    # 模拟 GPT-SoVITS 端点不可达时自动降级到 edge-tts
    async def failing_gptsovits(_self, _request):
        raise SpeechProviderError("endpoint offline")
        yield b""  # pragma: no cover

    async def fake_edge(_voice, text, *, speed=1.0):
        yield f"mp3:{text}:{speed}".encode("utf-8")

    monkeypatch.setattr(service.GptSovitsTtsAdapter, "synthesize", failing_gptsovits)
    monkeypatch.setattr(service, "synthesize_edge_tts", fake_edge)

    archive = _make_zip({
        "my_voice_v2pro.ckpt": b"ckpt-bytes",
        "my_voice_v2pro.pth": b"pth-bytes",
        "ref.wav": b"RIFFref",
    })
    svc = service.VoiceService(AsyncMock())
    app = FastAPI()
    app.include_router(router.router)
    app.dependency_overrides[router._get_service] = lambda: svc
    app.dependency_overrides[router.get_stream_user_id] = lambda: 12
    monkeypatch.setattr(router, "_limit", AsyncMock())
    async with AsyncClient(transport=ASGITransport(app=app), base_url="http://test") as client:
        imported = await client.post(
            "/api/voice/import-onnx",
            data={"name": "我的 GPT-SoVITS"},
            files={"package": ("voice.zip", archive, "application/zip")},
        )
        assert imported.status_code == 200
        created = VoiceProfileItem.model_validate(imported.json())
        downloaded = await client.get(f"/api/voice/download/{created.id}")

    assert created.model_id == LOCAL_GPTSOVITS_TTS_MODEL_ID
    assert created.is_local is True
    assert created.status == "ready"
    saved = stored_profiles[created.id]
    assert is_minio_uri(saved.upstream_voice_id)

    (uploaded_file, upload_workers), = fake_minio.upload_streams
    assert not isinstance(uploaded_file, io.BytesIO)
    assert uploaded_file.closed and upload_workers == 1

    assert downloaded.status_code == 200
    assert "GPT-SoVITS.zip" in downloaded.headers["content-disposition"]
    assert downloaded.content == archive
    assert fake_minio.downloaded_paths and not fake_minio.downloaded_paths[-1].exists()

    stream, media_type = await svc.preview(12, PlaybackRequest(voice_id=created.id, text="你好世界", speed=1.1))
    assert media_type == "audio/mpeg"
    assert [chunk async for chunk in stream] == [b"mp3:\xe4\xbd\xa0\xe5\xa5\xbd\xe4\xb8\x96\xe7\x95\x8c:1.1"]

    deleted = await svc.delete(12, created.id)
    assert deleted.ok and deleted.remote_deleted
    assert await storage.exists(saved.upstream_voice_id) is False
    assert not (tmp_path / "cache" / "12" / str(created.id)).exists()
