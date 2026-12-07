# 验证本地免费语音模块：ONNX 音色包校验/解压/打包防穿越、免费内置配置列表、SenseVoice 与离线兜底 TTS 自动预热/降级/按需重试、语速与自定义试听。

from contextlib import asynccontextmanager
import io
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock
from uuid import uuid4
import zipfile

import pytest

from app.core.exceptions import ApplicationError
from app.infra.speech import (
    BUILTIN_EDGE_VOICES,
    LOCAL_ASR_SENSEVOICE_ID,
    LOCAL_OFFLINE_TTS_HUAYAN_ID,
    LOCAL_ONNX_TTS_MODEL_ID,
    SpeechInputError,
    SpeechProviderError,
    ensure_offline_tts_model_downloaded,
    ensure_sensevoice_model_downloaded,
    extract_onnx_voice_zip,
    is_offline_tts_ready,
    is_sensevoice_ready,
    pack_onnx_voice_zip,
    synthesize_local_onnx_wav,
)
from app.infra.speech import local as local_speech
from app.modules.voice import service
from app.modules.voice.schemas import PlaybackRequest


def _make_zip(entries: dict[str, bytes]) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        for name, data in entries.items():
            zf.writestr(name, data)
    return buf.getvalue()


def test_sensevoice_and_offline_tts_ready_check_noop_when_present(tmp_path):
    sv_dir = tmp_path / "sensevoice"
    assert not is_sensevoice_ready(sv_dir)
    sv_dir.mkdir()
    (sv_dir / "model.int8.onnx").write_bytes(b"onnx")
    (sv_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    assert is_sensevoice_ready(sv_dir)
    assert ensure_sensevoice_model_downloaded(sv_dir, urls=()) is True

    tts_dir = tmp_path / "offline_tts"
    assert not is_offline_tts_ready(tts_dir)
    tts_dir.mkdir()
    (tts_dir / "zh_CN-huayan-medium.onnx").write_bytes(b"onnx")
    (tts_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")
    assert is_offline_tts_ready(tts_dir)
    assert ensure_offline_tts_model_downloaded(tts_dir, urls=()) is True


@pytest.mark.asyncio
async def test_huayan_not_ready_triggers_background_retry_with_friendly_message(monkeypatch, tmp_path):
    empty_dir = tmp_path / "missing_huayan"
    triggered: list = []
    monkeypatch.setattr(
        local_speech._ModelArchiveManager,
        "schedule_background_download",
        lambda _self, model_dir: triggered.append(model_dir) or True,
    )

    with pytest.raises(SpeechProviderError, match="华研语音模型正在后台下载中"):
        async for _ in synthesize_local_onnx_wav(empty_dir, "测试", is_builtin_huayan=True):
            pass
    assert triggered == [empty_dir]


def test_extract_and_pack_onnx_voice_zip_roundtrip(tmp_path):
    raw = _make_zip({
        "my_voice.onnx": b"fake-onnx-binary",
        "tokens.txt": b"a 0\nb 1\n",
        "espeak-ng-data/phontab": b"phon",
    })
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
        LOCAL_OFFLINE_TTS_HUAYAN_ID,
    ]


@pytest.mark.asyncio
async def test_edge_tts_failure_auto_falls_back_to_local_offline_onnx_with_custom_text_and_speed(monkeypatch, tmp_path):
    offline_dir = tmp_path / "offline_tts"
    offline_dir.mkdir()
    (offline_dir / "zh_CN-huayan-medium.onnx").write_bytes(b"onnx")
    (offline_dir / "tokens.txt").write_text("a 0\n", encoding="utf-8")

    async def failing_edge(_voice, _text, *, speed=1.0):
        raise SpeechProviderError("network unreachable")
        yield b""  # pragma: no cover

    captured = {}

    async def fake_offline_wav(voice_dir, text, *, num_threads=2, speed=1.0, is_builtin_huayan=False):
        captured["voice_dir"] = voice_dir
        captured["text"] = text
        captured["speed"] = speed
        captured["is_builtin_huayan"] = is_builtin_huayan
        yield b"RIFFfakewav"

    monkeypatch.setattr(service, "synthesize_edge_tts", failing_edge)
    monkeypatch.setattr(service, "synthesize_local_onnx_wav", fake_offline_wav)
    monkeypatch.setattr(service.settings.voice, "offline_tts_model_dir", str(offline_dir))

    svc = service.VoiceService(AsyncMock())
    stream, media_type = await svc.preview(
        1,
        PlaybackRequest(system_model_id=BUILTIN_EDGE_VOICES[0].id, speed=1.2, text="自定义试听台词"),
    )
    chunks = [chunk async for chunk in stream]
    assert media_type == "audio/wav"
    assert chunks == [b"RIFFfakewav"]
    assert captured == {
        "voice_dir": offline_dir,
        "text": "自定义试听台词",
        "speed": 1.2,
        "is_builtin_huayan": True,
    }


@pytest.mark.asyncio
async def test_import_download_and_delete_local_onnx_voice_without_remote_call(monkeypatch, tmp_path):
    stored_profiles = {}
    session = SimpleNamespace(commit=AsyncMock())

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

    repo = SimpleNamespace(add=AsyncMock(side_effect=repo_add), get_owned=AsyncMock(side_effect=repo_get), delete=AsyncMock(side_effect=repo_delete))
    dashscope_factory = Mock(side_effect=AssertionError("本地音色不应调用百炼接口"))

    @asynccontextmanager
    async def open_session():
        yield session

    monkeypatch.setattr(service, "open_session", open_session)
    monkeypatch.setattr(service, "VoiceProfileRepository", Mock(return_value=repo))
    monkeypatch.setattr(service, "_provider", dashscope_factory)
    monkeypatch.setattr(service.settings.voice, "storage_dir", str(tmp_path))

    svc = service.VoiceService(AsyncMock())
    archive = _make_zip({"custom.onnx": b"onnx-bytes", "tokens.txt": b"a 0\n"})
    created = await svc.import_onnx_voice(10, "我的音色", archive)
    assert created.is_local is True
    assert created.status == "ready"
    assert created.model_id == LOCAL_ONNX_TTS_MODEL_ID

    filename, downloaded = await svc.download_onnx_voice(10, created.id)
    assert filename == "我的音色.zip"
    with zipfile.ZipFile(io.BytesIO(downloaded), "r") as zf:
        assert "custom.onnx" in zf.namelist()

    deleted = await svc.delete(10, created.id)
    assert deleted.ok and deleted.remote_deleted
    assert not (tmp_path / "profiles" / "10" / str(created.id)).exists()

    with pytest.raises(ApplicationError) as exc_info:
        await svc.download_onnx_voice(10, created.id)
    assert exc_info.value.code == "VOICE_NOT_FOUND"
