# 验证本地免费语音模块：ONNX 音色包防 Zip Slip/Zip Bomb 校验、MinIO 持久化与按需缓存推理、TtsFallbackChain 降级链、免费内置配置列表与语速试听。

from contextlib import asynccontextmanager
import io
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock
from uuid import uuid4
import zipfile

import pytest

from app.core.exceptions import ApplicationError
from app.infra.object_storage import ObjectStorage, is_minio_uri
from app.infra.speech import (
    BUILTIN_EDGE_VOICES,
    LOCAL_ASR_SENSEVOICE_ID,
    BUILTIN_KOKORO_VOICES,
    LOCAL_ONNX_TTS_MODEL_ID,
    SpeechInputError,
    SpeechProviderError,
    TtsFallbackChain,
    TtsRequest,
    ensure_offline_tts_model_downloaded,
    ensure_sensevoice_model_downloaded,
    extract_onnx_voice_zip,
    is_kokoro_tts_ready,
    is_offline_tts_ready,
    is_sensevoice_ready,
    pack_onnx_voice_zip,
    synthesize_local_kokoro_wav,
    synthesize_local_onnx_wav,
    validate_onnx_voice_zip,
)
from app.infra.speech import local as local_speech
from app.modules.voice import service
from app.modules.voice.schemas import PlaybackRequest


def _make_zip(entries: dict[str, bytes], *, compression: int = zipfile.ZIP_DEFLATED) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=compression) as zf:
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

    def bucket_exists(self, bucket: str) -> bool:
        return bucket in self.buckets

    def make_bucket(self, bucket: str) -> None:
        self.buckets.add(bucket)

    def put_object(self, bucket: str, key: str, data, length: int, content_type: str = "") -> None:
        assert bucket in self.buckets
        raw = data.read(length)
        self.objects[(bucket, key)] = raw

    def fput_object(self, bucket: str, key: str, file_path: str, content_type: str = "") -> None:
        assert bucket in self.buckets
        self.objects[(bucket, key)] = Path(file_path).read_bytes()

    def stat_object(self, bucket: str, key: str) -> dict:
        if (bucket, key) not in self.objects:
            raise _FakeMinioError("NoSuchKey")
        return {"size": len(self.objects[(bucket, key)])}

    def fget_object(self, bucket: str, key: str, dest_path: str) -> None:
        if (bucket, key) not in self.objects:
            raise _FakeMinioError("NoSuchKey")
        Path(dest_path).write_bytes(self.objects[(bucket, key)])

    def remove_object(self, bucket: str, key: str) -> None:
        self.objects.pop((bucket, key), None)


def test_sensevoice_and_offline_tts_ready_check_noop_when_present(tmp_path):
    sv_dir = tmp_path / "sensevoice"
    assert not is_sensevoice_ready(sv_dir)
    sv_dir.mkdir()
    (sv_dir / "model.int8.onnx").write_bytes(b"onnx")
    (sv_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    assert is_sensevoice_ready(sv_dir)
    assert ensure_sensevoice_model_downloaded(sv_dir, urls=()) is True

    tts_dir = tmp_path / "kokoro_tts"
    assert not is_kokoro_tts_ready(tts_dir)
    (tts_dir / "espeak-ng-data").mkdir(parents=True)
    (tts_dir / "model.onnx").write_bytes(b"onnx")
    (tts_dir / "voices.bin").write_bytes(b"voices")
    (tts_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    (tts_dir / "lexicon-zh.txt").write_text("你 ni3\n", encoding="utf-8")
    assert is_kokoro_tts_ready(tts_dir)
    assert ensure_offline_tts_model_downloaded(tts_dir, urls=()) is True


@pytest.mark.asyncio
async def test_kokoro_not_ready_triggers_background_retry_with_friendly_message(monkeypatch, tmp_path):
    empty_dir = tmp_path / "missing_kokoro"
    triggered: list = []
    monkeypatch.setattr(
        local_speech._ModelArchiveManager,
        "schedule_background_download",
        lambda _self, model_dir: triggered.append(model_dir) or True,
    )

    with pytest.raises(SpeechProviderError, match="Kokoro 离线语音模型正在后台下载中"):
        async for _ in synthesize_local_kokoro_wav(empty_dir, "测试"):
            pass
    assert triggered == [empty_dir]


def test_extract_and_pack_onnx_voice_zip_roundtrip(tmp_path):
    raw = _make_zip({
        "my_voice.onnx": b"fake-onnx-binary",
        "tokens.txt": b"a 0\nb 1\n",
        "espeak-ng-data/phontab": b"phon",
    })
    validate_onnx_voice_zip(raw)
    target = tmp_path / "voice_1"
    onnx_file, tokens_file, espeak_dir = extract_onnx_voice_zip(raw, target)
    assert onnx_file.name == "my_voice.onnx"
    assert tokens_file.name == "tokens.txt"
    assert espeak_dir is not None and espeak_dir.name == "espeak-ng-data"

    exported = pack_onnx_voice_zip(target)
    with zipfile.ZipFile(io.BytesIO(exported), "r") as zf:
        names = set(zf.namelist())
    assert {"my_voice.onnx", "tokens.txt", "espeak-ng-data/phontab"}.issubset(names)


def test_extract_onnx_voice_zip_rejects_missing_assets_and_bad_archive(tmp_path):
    with pytest.raises(SpeechInputError, match="有效的 .zip"):
        extract_onnx_voice_zip(b"not-a-zip", tmp_path / "bad")

    with pytest.raises(SpeechInputError, match="tokens.txt"):
        extract_onnx_voice_zip(_make_zip({"only.onnx": b"123"}), tmp_path / "no_tokens")

    with pytest.raises(SpeechInputError, match=".onnx"):
        extract_onnx_voice_zip(_make_zip({"tokens.txt": b"a 0\n"}), tmp_path / "no_onnx")


def test_onnx_zip_rejects_zip_bomb_file_count_and_path_traversal(tmp_path):
    # 高压缩比 Zip Bomb（总解压体积超限）
    bomb = _make_zip({"model.onnx": b"\0" * (256 * 1024), "tokens.txt": b"a 0\n"})
    with pytest.raises(SpeechInputError, match="总体积超过安全上限"):
        validate_onnx_voice_zip(bomb, max_uncompressed_bytes=64 * 1024, max_single_file_bytes=512 * 1024)
    target = tmp_path / "bomb_dir"
    with pytest.raises(SpeechInputError, match="总体积超过安全上限"):
        extract_onnx_voice_zip(bomb, target, max_uncompressed_bytes=64 * 1024, max_single_file_bytes=512 * 1024)
    assert not target.exists()

    # 单文件超限
    with pytest.raises(SpeechInputError, match="单个文件解压体积超过安全上限"):
        validate_onnx_voice_zip(bomb, max_uncompressed_bytes=512 * 1024, max_single_file_bytes=64 * 1024)

    # 文件数超限
    many_files = _make_zip({f"f_{i}.txt": b"x" for i in range(6)})
    with pytest.raises(SpeechInputError, match="文件数量超过上限"):
        validate_onnx_voice_zip(many_files, max_files=3)

    # Zip Slip 路径穿越
    traversal = _make_zip({"../escape.onnx": b"bad", "tokens.txt": b"a 0\n"})
    with pytest.raises(SpeechInputError, match="非法穿越路径"):
        validate_onnx_voice_zip(traversal)


@pytest.mark.asyncio
async def test_tts_fallback_chain_switches_to_secondary_on_first_frame_failure():
    class _FailingAdapter:
        name = "primary"
        media_type = "audio/mpeg"

        def is_available(self) -> bool:
            return True

        async def synthesize(self, _request: TtsRequest):
            raise SpeechProviderError("primary down")
            yield b""  # pragma: no cover

    class _UnavailableAdapter:
        name = "skipped"
        media_type = "audio/ogg"

        def is_available(self) -> bool:
            return False

        async def synthesize(self, _request: TtsRequest):
            raise AssertionError("不可用适配器不应被调用")
            yield b""  # pragma: no cover

    class _BackupAdapter:
        name = "backup"
        media_type = "audio/wav"

        def is_available(self) -> bool:
            return True

        async def synthesize(self, request: TtsRequest):
            yield f"wav:{request.text}:{request.speed}".encode("utf-8")

    chain = TtsFallbackChain([_FailingAdapter(), _UnavailableAdapter(), _BackupAdapter()])
    result = await chain.synthesize(TtsRequest(text="你好", speed=1.1))
    assert result.media_type == "audio/wav"
    assert [chunk async for chunk in result.stream] == [b"wav:\xe4\xbd\xa0\xe5\xa5\xbd:1.1"]


@pytest.mark.asyncio
async def test_voice_config_exposes_builtin_free_asr_edge_and_offline_tts_without_dashscope(monkeypatch):
    session = SimpleNamespace()
    catalog = SimpleNamespace(list_speech_models=AsyncMock(return_value=[]))
    repo = SimpleNamespace(list_owned=AsyncMock(return_value=[]))

    @asynccontextmanager
    async def open_session():
        yield session

    monkeypatch.setattr(service, "open_session", open_session)
    monkeypatch.setattr(service, "ModelCatalogService", Mock(return_value=catalog))
    monkeypatch.setattr(service, "VoiceProfileRepository", Mock(return_value=repo))

    cfg = await service.VoiceService(AsyncMock()).config(user_id=7)
    assert cfg.asr_models[0].id == LOCAL_ASR_SENSEVOICE_ID
    assert [v.id for v in cfg.system_voices] == [
        *(v.id for v in BUILTIN_EDGE_VOICES),
        *(v.id for v in BUILTIN_KOKORO_VOICES),
    ]


@pytest.mark.asyncio
async def test_kokoro_builtin_voice_synthesizes_with_sid_and_speed(monkeypatch, tmp_path):
    offline_dir = tmp_path / "kokoro_tts"
    (offline_dir / "espeak-ng-data").mkdir(parents=True)
    (offline_dir / "model.onnx").write_bytes(b"onnx")
    (offline_dir / "voices.bin").write_bytes(b"voices")
    (offline_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    (offline_dir / "lexicon-zh.txt").write_text("你 ni3\n", encoding="utf-8")

    captured = {}

    async def fake_kokoro_wav(model_dir, text, *, sid=3, num_threads=2, speed=1.0):
        captured["model_dir"] = model_dir
        captured["text"] = text
        captured["sid"] = sid
        captured["speed"] = speed
        yield b"RIFFkokorowav"

    monkeypatch.setattr(service, "synthesize_local_kokoro_wav", fake_kokoro_wav)
    monkeypatch.setattr(service.settings.voice, "offline_tts_model_dir", str(offline_dir))

    svc = service.VoiceService(AsyncMock())
    stream, media_type = await svc.preview(
        1,
        PlaybackRequest(system_model_id=BUILTIN_KOKORO_VOICES[1].id, speed=1.2, text="自定义试听台词"),
    )
    chunks = [chunk async for chunk in stream]
    assert media_type == "audio/wav"
    assert chunks == [b"RIFFkokorowav"]
    assert captured == {
        "model_dir": offline_dir,
        "text": "自定义试听台词",
        "sid": BUILTIN_KOKORO_VOICES[1].sid,
        "speed": 1.2,
    }


@pytest.mark.asyncio
async def test_import_download_synthesize_and_delete_onnx_voice_in_minio(monkeypatch, tmp_path):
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
    dashscope_factory = Mock(side_effect=AssertionError("自有音色不应调用百炼接口"))

    @asynccontextmanager
    async def open_session():
        yield session

    monkeypatch.setattr(service, "open_session", open_session)
    monkeypatch.setattr(service, "VoiceProfileRepository", Mock(return_value=repo))
    monkeypatch.setattr(service, "_provider", dashscope_factory)
    monkeypatch.setattr(service, "get_object_storage", lambda: storage)
    monkeypatch.setattr(service.settings.voice, "storage_dir", str(tmp_path))

    svc = service.VoiceService(AsyncMock())
    archive = _make_zip({"custom.onnx": b"onnx-bytes", "tokens.txt": b"a 0\n"})
    created = await svc.import_onnx_voice(10, "我的音色", archive)
    assert created.is_local is True
    assert created.status == "ready"
    assert created.model_id == LOCAL_ONNX_TTS_MODEL_ID

    saved_profile = stored_profiles[created.id]
    assert is_minio_uri(saved_profile.upstream_voice_id)
    assert await storage.exists(saved_profile.upstream_voice_id) is True
    # 导入阶段仅存 MinIO，不在本地持久化落盘
    assert not (tmp_path / "profiles" / "10" / str(created.id)).exists()
    assert not (tmp_path / "cache" / "10" / str(created.id)).exists()

    # 下载直接返回 MinIO 原始归档
    async with svc.open_onnx_voice_download(10, created.id) as (filename, downloaded):
        assert filename == "我的音色.zip"
        assert downloaded.read_bytes() == archive

    # 推理时按需拉取至本地可重建缓存目录
    synthesized_dirs: list[Path] = []

    async def fake_synth(voice_dir, _text, *, num_threads=2, speed=1.0):
        synthesized_dirs.append(voice_dir)
        yield b"RIFFcached"

    monkeypatch.setattr(service, "synthesize_local_onnx_wav", fake_synth)
    stream, media_type = await svc.preview(10, PlaybackRequest(voice_id=created.id, text="你好"))
    assert media_type == "audio/wav"
    assert [c async for c in stream] == [b"RIFFcached"]
    cache_dir = tmp_path / "cache" / "10" / str(created.id)
    assert synthesized_dirs == [cache_dir]
    assert is_offline_tts_ready(cache_dir)

    # 删除时同步清理 MinIO 对象与本地推理缓存
    deleted = await svc.delete(10, created.id)
    assert deleted.ok and deleted.remote_deleted
    assert await storage.exists(saved_profile.upstream_voice_id) is False
    assert not cache_dir.exists()

    with pytest.raises(ApplicationError) as exc_info:
        async with svc.open_onnx_voice_download(10, created.id):
            pytest.fail("已删除音色的下载不能进入上下文")
    assert exc_info.value.code == "VOICE_NOT_FOUND"
