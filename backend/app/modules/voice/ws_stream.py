"""全双工二进制 WebSocket 实时语音对话通道（WS /api/voice/ws）：

- 上行：客户端边说边推 16kHz/16bit 单声道原始 PCM 二进制帧，停顿时发 `speech_end` 零上传延迟触发转写；
- 下行：LLM 流式生成配合首句逗号/16字极速快切，支持两种音频下发模式：
  1) `stream_pcm=true`（新版客户端）：TTS 边合成边增量解码为 24kHz/16bit 单声道原始 PCM 分片直推，消除整句攒包与端侧 MediaPlayer 冷启动延迟；
  2) `stream_pcm=false`（兼容旧版客户端）：按句拼接原始 MP3/WAV 整帧下发；
- 打断：同一条长连接接收 `interrupt` 指令，毫秒级级联取消在途 LLM 与 TTS 任务。
"""

from __future__ import annotations

import asyncio
from contextlib import aclosing, nullcontext, suppress
import json
import re
import struct
from typing import Any
from uuid import UUID

import av
from fastapi import WebSocket, WebSocketDisconnect
import numpy as np

from app.core.exceptions import ApplicationError, UnauthorizedError
from app.core.logging import get_logger
from app.core.security import decode_access_token
from app.infra.database import open_session
from app.infra.speech import MAX_ASR_WAV_BYTES
from app.modules.auth.sessions import AccessIdentity, authorized_user
from app.modules.auth.streams import _wait_for_revocation
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.service import ChatService

from .chat_stream import _CODE_BLOCK_RE, _clean_spoken_fragment
from .schemas import PlaybackRequest
from .service import VoiceService

logger = get_logger(__name__)

PCM_STREAM_SAMPLE_RATE = 24_000
PCM_STREAM_MEDIA_TYPE = f"audio/pcm;rate={PCM_STREAM_SAMPLE_RATE};channels=1;bits=16"
_PCM_MIN_EMIT_BYTES = 4_800  # 100ms @ 24kHz s16le mono (48,000 B/s)

_FIRST_CLAUSE_MIN_CHARS = 4
_FIRST_CLAUSE_HARD_CHARS = 16
_NEXT_SENTENCE_MIN_CHARS = 8
_LONG_COMMA_SPLIT_CHARS = 24
_MAX_CHUNK_CHARS = 80
_FIRST_CLAUSE_RE = re.compile(r"[，,、：:。！？!?；;\n]|\.(?=\s)")
_SENTENCE_END_RE = re.compile(r"[。！？!?；;\n]|\.(?=\s)")
_COMMA_RE = re.compile(r"[，,、：:]")


def _has_spoken_chars(text: str) -> bool:
    return any(ch.isalnum() for ch in text)


class FastSentenceBuffer:
    """低延迟流式断句缓冲区：首句遇标点满 4 字或无标点满 16 字即刻触发 TTS，显著降低首字发声延迟（TTFA）。"""

    def __init__(self) -> None:
        self._full = ""
        self._cursor = 0
        self._emitted_count = 0

    def feed(self, chunk: str) -> list[str]:
        if not chunk:
            return []
        self._full += chunk
        return self._extract(flush=False)

    def flush(self) -> list[str]:
        return self._extract(flush=True)

    def _extract(self, *, flush: bool) -> list[str]:
        if not flush and self._full.count("```") % 2 == 1:
            return []
        if "```" in self._full[self._cursor:]:
            tail = _CODE_BLOCK_RE.sub(" 代码见文字回复。", self._full[self._cursor:])
            self._full = self._full[:self._cursor] + tail
        remaining = self._full[self._cursor:]
        if not remaining:
            return []

        sentences: list[str] = []
        consumed = 0

        while True:
            slice_text = remaining[consumed:]
            if not slice_text:
                break

            # 首句极速起播：遇到标点满 4 字立刻送出；无标点超过 16 字也立刻切分抢跑
            if self._emitted_count == 0:
                m = _FIRST_CLAUSE_RE.search(slice_text)
                if m is not None and m.end() <= _FIRST_CLAUSE_HARD_CHARS + 4:
                    cleaned = _clean_spoken_fragment(slice_text[:m.end()])
                    if _has_spoken_chars(cleaned) and (len(cleaned) >= _FIRST_CLAUSE_MIN_CHARS or flush):
                        sentences.append(cleaned)
                        self._emitted_count += 1
                        consumed += m.end()
                        continue
                if not flush and len(slice_text) >= _FIRST_CLAUSE_HARD_CHARS:
                    # 若紧邻硬切点有句末标点，一并吞掉避免留下孤立标点
                    cut = _FIRST_CLAUSE_HARD_CHARS
                    if cut < len(slice_text) and _SENTENCE_END_RE.match(slice_text[cut]):
                        cut += 1
                    cleaned = _clean_spoken_fragment(slice_text[:cut])
                    if _has_spoken_chars(cleaned):
                        sentences.append(cleaned)
                        self._emitted_count += 1
                    consumed += cut
                    continue

            # 后续常规断句：优先按句末标点切分
            m = _SENTENCE_END_RE.search(slice_text)
            if m is not None:
                cleaned = _clean_spoken_fragment(slice_text[:m.end()])
                if _has_spoken_chars(cleaned) and (len(cleaned) >= _NEXT_SENTENCE_MIN_CHARS or flush):
                    sentences.append(cleaned)
                    self._emitted_count += 1
                    consumed += m.end()
                    continue
                if not _has_spoken_chars(cleaned):
                    consumed += m.end()
                    continue

            # 长句防拖延：超过 24 字遇逗号也切分
            if len(slice_text) >= _LONG_COMMA_SPLIT_CHARS:
                cm = _COMMA_RE.search(slice_text, _NEXT_SENTENCE_MIN_CHARS)
                if cm is not None:
                    cleaned = _clean_spoken_fragment(slice_text[:cm.end()])
                    if _has_spoken_chars(cleaned):
                        sentences.append(cleaned)
                        self._emitted_count += 1
                        consumed += cm.end()
                        continue

            # 硬上限保护
            if not flush and len(slice_text) >= _MAX_CHUNK_CHARS:
                cleaned = _clean_spoken_fragment(slice_text[:_MAX_CHUNK_CHARS])
                if _has_spoken_chars(cleaned):
                    sentences.append(cleaned)
                    self._emitted_count += 1
                consumed += _MAX_CHUNK_CHARS
                continue

            break

        if flush and consumed < len(remaining):
            tail = _clean_spoken_fragment(remaining[consumed:])
            if _has_spoken_chars(tail):
                sentences.append(tail)
                self._emitted_count += 1
            consumed = len(remaining)

        self._cursor += consumed
        return sentences


class StreamingPcmDecoder:
    """将上游流式 MP3 / WAV 分片增量解码并重采样为 24kHz 16-bit 单声道 PCM 分片。"""

    def __init__(
        self,
        media_type: str,
        *,
        target_rate: int = PCM_STREAM_SAMPLE_RATE,
        min_emit_bytes: int = _PCM_MIN_EMIT_BYTES,
    ) -> None:
        self._media_type = media_type.lower()
        self._target_rate = target_rate
        self._min_emit_bytes = min_emit_bytes
        self._is_wav = "wav" in self._media_type
        self._is_mp3 = "mpeg" in self._media_type or "mp3" in self._media_type
        self._out_buf = bytearray()

        self._mp3_codec = av.CodecContext.create("mp3", "r") if self._is_mp3 else None
        self._resampler = av.AudioResampler(format="s16", layout="mono", rate=target_rate)

        self._wav_header_buf = bytearray()
        self._wav_header_parsed = False
        self._wav_rate = target_rate
        self._wav_channels = 1
        self._wav_bits = 16
        self._wav_remainder = bytearray()

    def _drain_ready_chunks(self, *, flush: bool = False) -> list[bytes]:
        chunks: list[bytes] = []
        while len(self._out_buf) >= self._min_emit_bytes:
            take = self._min_emit_bytes - (self._min_emit_bytes % 2)
            chunks.append(bytes(self._out_buf[:take]))
            del self._out_buf[:take]
        if flush and len(self._out_buf) >= 2:
            even_len = len(self._out_buf) - (len(self._out_buf) % 2)
            chunks.append(bytes(self._out_buf[:even_len]))
            self._out_buf.clear()
        return chunks

    def _push_audio_frame(self, af: av.AudioFrame) -> None:
        for rf in self._resampler.resample(af):
            self._out_buf.extend(bytes(rf.planes[0]))

    def _feed_mp3(self, data: bytes) -> None:
        assert self._mp3_codec is not None
        for pkt in self._mp3_codec.parse(data):
            try:
                for af in self._mp3_codec.decode(pkt):
                    self._push_audio_frame(af)
            except av.InvalidDataError:
                continue

    def _feed_wav_pcm(self, pcm_bytes: bytes) -> None:
        if not pcm_bytes or self._wav_bits != 16:
            return
        frame_bytes = 2 * self._wav_channels
        self._wav_remainder.extend(pcm_bytes)
        usable = len(self._wav_remainder) - (len(self._wav_remainder) % frame_bytes)
        if usable <= 0:
            return
        raw = bytes(self._wav_remainder[:usable])
        del self._wav_remainder[:usable]

        if self._wav_rate == self._target_rate and self._wav_channels == 1:
            self._out_buf.extend(raw)
            return

        arr = np.frombuffer(raw, dtype=np.int16)
        if self._wav_channels > 1:
            arr = arr.reshape(-1, self._wav_channels).mean(axis=1).astype(np.int16)
        af = av.AudioFrame.from_ndarray(arr.reshape(1, -1), format="s16", layout="mono")
        af.sample_rate = self._wav_rate
        self._push_audio_frame(af)

    def _parse_wav_header(self) -> bytes | None:
        buf = self._wav_header_buf
        if len(buf) < 44 or buf[:4] != b"RIFF" or buf[8:12] != b"WAVE":
            return None
        pos = 12
        while pos + 8 <= len(buf):
            chunk_id = bytes(buf[pos:pos + 4])
            chunk_size = struct.unpack_from("<I", buf, pos + 4)[0]
            pos += 8
            if chunk_id == b"fmt ":
                if pos + chunk_size > len(buf):
                    return None
                if chunk_size >= 16:
                    _, channels, sample_rate, _, _, bits = struct.unpack_from("<HHIIHH", buf, pos)
                    self._wav_channels = max(1, int(channels))
                    self._wav_rate = max(8_000, int(sample_rate))
                    self._wav_bits = int(bits)
                pos += chunk_size + (chunk_size % 2)
            elif chunk_id == b"data":
                self._wav_header_parsed = True
                return bytes(buf[pos:])
            else:
                if pos + chunk_size > len(buf):
                    return None
                pos += chunk_size + (chunk_size % 2)
        return None

    def feed(self, data: bytes) -> list[bytes]:
        if not data:
            return []
        if self._is_mp3:
            self._feed_mp3(data)
            return self._drain_ready_chunks(flush=False)
        if self._is_wav:
            if not self._wav_header_parsed:
                self._wav_header_buf.extend(data)
                initial_pcm = self._parse_wav_header()
                if initial_pcm is None:
                    return []
                self._wav_header_buf.clear()
                self._feed_wav_pcm(initial_pcm)
            else:
                self._feed_wav_pcm(data)
            return self._drain_ready_chunks(flush=False)
        return []

    def flush(self) -> list[bytes]:
        if self._is_mp3 and self._mp3_codec is not None:
            for pkt in self._mp3_codec.parse(b""):
                try:
                    for af in self._mp3_codec.decode(pkt):
                        self._push_audio_frame(af)
                except av.InvalidDataError:
                    continue
            with suppress(av.InvalidDataError, av.EOFError):
                for af in self._mp3_codec.decode(None):
                    self._push_audio_frame(af)
            for rf in self._resampler.resample(None):
                self._out_buf.extend(bytes(rf.planes[0]))
        elif self._is_wav and self._wav_header_parsed:
            for rf in self._resampler.resample(None):
                self._out_buf.extend(bytes(rf.planes[0]))
        return self._drain_ready_chunks(flush=True)


def _pcm16_to_wav(pcm: bytes, sample_rate: int = 16_000) -> bytes:
    header = struct.pack(
        "<4sI4s4sIHHIIHH4sI",
        b"RIFF",
        36 + len(pcm),
        b"WAVE",
        b"fmt ",
        16,
        1,  # PCM
        1,  # Mono
        sample_rate,
        sample_rate * 2,
        2,
        16,
        b"data",
        len(pcm),
    )
    return header + pcm


async def _authenticate_ws(websocket: WebSocket) -> AccessIdentity:
    auth_header = websocket.headers.get("authorization", "")
    token = ""
    if auth_header.lower().startswith("bearer "):
        token = auth_header[7:].strip()
    if not token:
        token = (websocket.query_params.get("token") or "").strip()
    if not token:
        raise UnauthorizedError("缺少认证令牌")

    payload = decode_access_token(token)
    try:
        identity = AccessIdentity(int(payload["sub"]), UUID(payload["sid"]))
    except (ValueError, TypeError, KeyError, AttributeError) as exc:
        raise UnauthorizedError("访问令牌标识无效", code="INVALID_TOKEN") from exc

    async with open_session() as session:
        user = await authorized_user(session, identity)
        if user is None:
            raise UnauthorizedError("会话已失效，请重新登录", code="SESSION_REVOKED")
    return identity


async def handle_voice_websocket(
    websocket: WebSocket,
    voice_service: VoiceService,
    chat_service: ChatService,
) -> None:
    """管理单条全双工语音 WebSocket 连接生命周期。"""
    try:
        identity = await _authenticate_ws(websocket)
    except UnauthorizedError as exc:
        await websocket.accept()
        await websocket.close(code=4401, reason=exc.message[:100])
        return

    await websocket.accept()
    send_lock = asyncio.Lock()

    async def send_json_safe(payload: dict[str, Any]) -> None:
        async with send_lock:
            await websocket.send_text(json.dumps(payload, ensure_ascii=False))

    async def send_audio_frame(turn_id: int, seq: int, media_type: str, raw_audio: bytes) -> None:
        async with send_lock:
            await websocket.send_text(
                json.dumps(
                    {
                        "type": "audio_meta",
                        "turn_id": turn_id,
                        "seq": seq,
                        "media_type": media_type,
                    },
                    ensure_ascii=False,
                )
            )
            await websocket.send_bytes(raw_audio)

    # 会话配置状态
    session_cfg: dict[str, Any] = {
        "thread_id": None,
        "asr_model_id": "local:sensevoice-small",
        "voice_id": None,
        "system_model_id": "local:edge-tts:zh-CN-XiaoxiaoNeural",
        "speed": 1.0,
        "kb_ids": [],
        "models": {},
        "stream_pcm": False,
    }
    pcm_buffer = bytearray()
    turn_counter = 0
    active_turn_task: asyncio.Task[None] | None = None

    async def cancel_active_turn(*, notify_abort: bool = False) -> None:
        nonlocal active_turn_task
        task = active_turn_task
        active_turn_task = None
        if task is not None and not task.done():
            task.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await task
        if notify_abort:
            with suppress(Exception):
                await send_json_safe({"type": "audio_abort", "turn_id": turn_counter})

    async def run_turn(turn_id: int, wav_bytes: bytes | None, pre_text: str | None) -> None:
        thread_raw = session_cfg.get("thread_id")
        if not thread_raw:
            await send_json_safe({"type": "error", "code": "MISSING_THREAD", "message": "缺少会话 ID"})
            await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
            return
        try:
            thread_uuid = UUID(str(thread_raw))
        except ValueError:
            await send_json_safe({"type": "error", "code": "INVALID_THREAD", "message": "会话 ID 格式无效"})
            await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
            return

        asr_model_id = str(session_cfg.get("asr_model_id") or "local:sensevoice-small")
        raw_voice_id = session_cfg.get("voice_id")
        try:
            voice_uuid = UUID(str(raw_voice_id)) if raw_voice_id else None
            kb_ids = [UUID(str(x)) for x in (session_cfg.get("kb_ids") or [])]
        except ValueError:
            await send_json_safe({"type": "error", "code": "INVALID_PARAM", "message": "音色或知识库 ID 格式无效"})
            await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
            return
        system_model_id = str(session_cfg.get("system_model_id")) if session_cfg.get("system_model_id") else None
        speed = max(0.8, min(1.4, float(session_cfg.get("speed") or 1.0)))
        models = dict(session_cfg.get("models") or {})
        stream_pcm = bool(session_cfg.get("stream_pcm"))

        if pre_text is not None and pre_text.strip():
            user_text = pre_text.strip()
        elif wav_bytes:
            try:
                transcription = await voice_service.transcribe(identity.user_id, asr_model_id, wav_bytes)
            except ApplicationError as exc:
                await send_json_safe({"type": "error", "code": exc.code, "message": exc.message})
                await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
                return
            user_text = transcription.text.strip()
        else:
            user_text = ""

        if not user_text:
            await send_json_safe({"type": "error", "code": "VOICE_EMPTY_TRANSCRIPT", "message": "没有识别到清晰的语音，请再说一次"})
            await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
            return

        await send_json_safe({"type": "transcript", "turn_id": turn_id, "text": user_text})

        tts_sem = asyncio.Semaphore(4)
        # 每句独立队列：流式 PCM 模式下边合成边推入分片，_drain_audio 按句序实时消费，消除整句攒包等待。
        tts_entries: list[tuple[int, asyncio.Queue[tuple[str, bytes] | Exception | None], asyncio.Task[None]]] = []
        tts_cancelled = False
        sentence_buf = FastSentenceBuffer()
        next_seq = 0
        chat_finished = asyncio.Event()
        tts_notify = asyncio.Event()

        async def _synthesize_clause(
            clause: str,
            out_q: asyncio.Queue[tuple[str, bytes] | Exception | None],
        ) -> None:
            try:
                async with tts_sem:
                    payload = PlaybackRequest(
                        voice_id=voice_uuid,
                        system_model_id=system_model_id,
                        speed=speed,
                        text=clause,
                    )
                    stream, media_type = await voice_service.preview(identity.user_id, payload)
                    if stream_pcm and ("mpeg" in media_type.lower() or "mp3" in media_type.lower() or "wav" in media_type.lower()):
                        decoder = StreamingPcmDecoder(media_type)
                        async with aclosing(stream):
                            async for part in stream:
                                if tts_cancelled:
                                    return
                                for pcm_chunk in decoder.feed(part):
                                    await out_q.put((PCM_STREAM_MEDIA_TYPE, pcm_chunk))
                        if not tts_cancelled:
                            for pcm_chunk in decoder.flush():
                                await out_q.put((PCM_STREAM_MEDIA_TYPE, pcm_chunk))
                    else:
                        chunks: list[bytes] = []
                        async with aclosing(stream):
                            async for part in stream:
                                if tts_cancelled:
                                    return
                                chunks.append(part)
                        merged = b"".join(chunks)
                        if merged and not tts_cancelled:
                            await out_q.put((media_type, merged))
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001
                await out_q.put(exc)
            finally:
                await out_q.put(None)

        def _schedule_clause(clause: str) -> None:
            nonlocal next_seq
            if tts_cancelled:
                return
            seq = next_seq
            next_seq += 1
            q: asyncio.Queue[tuple[str, bytes] | Exception | None] = asyncio.Queue()
            task = asyncio.create_task(_synthesize_clause(clause, q))
            tts_entries.append((seq, q, task))
            tts_notify.set()

        async def _cancel_tts() -> None:
            nonlocal tts_cancelled
            tts_cancelled = True
            for _, q, t in tts_entries:
                if not t.done():
                    t.cancel()
                with suppress(Exception):
                    q.put_nowait(None)
            for _, _, t in tts_entries:
                with suppress(asyncio.CancelledError, Exception):
                    await t
            tts_entries.clear()
            tts_notify.set()

        async def _drain_audio() -> None:
            idx = 0
            while True:
                if tts_cancelled:
                    return
                if idx < len(tts_entries):
                    seq, q, _ = tts_entries[idx]
                    idx += 1
                    while True:
                        if tts_cancelled:
                            return
                        item = await q.get()
                        if item is None or tts_cancelled:
                            break
                        if isinstance(item, Exception):
                            logger.warning("WS 语音单句合成失败", seq=seq, reason=str(item))
                            safe_msg = item.message if isinstance(item, ApplicationError) else "语音合成失败"
                            await send_json_safe({"type": "error", "code": "TTS_FAILED", "message": safe_msg})
                            break
                        media_type, raw_audio = item
                        if raw_audio:
                            await send_audio_frame(turn_id, seq, media_type, raw_audio)
                elif chat_finished.is_set():
                    return
                else:
                    tts_notify.clear()
                    if idx < len(tts_entries) or chat_finished.is_set() or tts_cancelled:
                        continue
                    await tts_notify.wait()

        drainer = asyncio.create_task(_drain_audio())
        try:
            chat_req = ChatStreamRequest(
                thread_id=thread_uuid,
                message=user_text,
                kb_ids=kb_ids,
                models=models,  # type: ignore[arg-type]
                voice_mode=True,
            )
            async with chat_service.prepare_run(identity.user_id, chat_req) as (execution, thread, prepared):
                async with aclosing(chat_service.stream_run(execution, thread, prepared)) as events:
                    async for ev in events:
                        if ev.event == "compliance_violation":
                            await _cancel_tts()
                            await send_json_safe({"type": "audio_abort", "turn_id": turn_id})
                            await send_json_safe({
                                "type": "error",
                                "code": "COMPLIANCE_VIOLATION",
                                "message": "当前回复触发内容安全策略已中止播报",
                            })
                            break
                        if ev.event == "token":
                            content = ev.data.get("content")
                            if isinstance(content, str) and content:
                                for clause in sentence_buf.feed(content):
                                    _schedule_clause(clause)
                                await send_json_safe({"type": "token", "turn_id": turn_id, "content": content})
                        elif ev.event == "done":
                            for tail in sentence_buf.flush():
                                _schedule_clause(tail)
                            break
                        elif ev.event == "error":
                            await send_json_safe({
                                "type": "error",
                                "code": "CHAT_ERROR",
                                "message": str(ev.data.get("message") or "对话生成失败"),
                            })
                            break
            chat_finished.set()
            tts_notify.set()
            await drainer
            await send_json_safe({"type": "done", "turn_id": turn_id, "status": "completed"})
        except ApplicationError as exc:
            await _cancel_tts()
            await send_json_safe({"type": "error", "code": exc.code, "message": exc.message})
            await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
        except asyncio.CancelledError:
            await _cancel_tts()
            if not drainer.done():
                drainer.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await drainer
            raise
        except Exception:  # noqa: BLE001
            logger.exception("WS 流式语音主链路异常", thread_id=str(thread_uuid))
            await _cancel_tts()
            await send_json_safe({"type": "error", "code": "VOICE_WS_ERROR", "message": "语音对话处理失败，请重试"})
            await send_json_safe({"type": "done", "turn_id": turn_id, "status": "error"})
        finally:
            chat_finished.set()
            tts_notify.set()
            if not drainer.done():
                drainer.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await drainer

    revocations = getattr(websocket.app.state, "session_revocations", None)
    revoke_ctx = revocations.subscribe(identity.sid) if revocations is not None else nullcontext(None)
    revoke_watcher: asyncio.Task[None] | None = None

    async def _watch_session_revocation(signal: asyncio.Event) -> None:
        await _wait_for_revocation(identity, signal)
        await cancel_active_turn(notify_abort=True)
        with suppress(Exception):
            await send_json_safe({"type": "error", "code": "SESSION_REVOKED", "message": "会话已失效，请重新登录"})
        with suppress(Exception):
            await websocket.close(code=4401, reason="会话已失效")

    await send_json_safe({"type": "ready"})

    with revoke_ctx as revoke_signal:
        if revoke_signal is not None:
            revoke_watcher = asyncio.create_task(_watch_session_revocation(revoke_signal))
        try:
            while True:
                msg = await websocket.receive()
                msg_type = msg.get("type")
                if msg_type == "websocket.disconnect":
                    break

                raw_bytes = msg.get("bytes")
                if raw_bytes is not None:
                    if len(pcm_buffer) + len(raw_bytes) <= MAX_ASR_WAV_BYTES - 44:
                        pcm_buffer.extend(raw_bytes)
                    continue

                raw_text = msg.get("text")
                if not raw_text:
                    continue
                try:
                    data = json.loads(raw_text)
                except json.JSONDecodeError:
                    continue
                if not isinstance(data, dict):
                    continue

                cmd = data.get("type")
                if cmd == "ping":
                    await send_json_safe({"type": "pong"})
                elif cmd == "session_start":
                    for key in (
                        "thread_id",
                        "asr_model_id",
                        "voice_id",
                        "system_model_id",
                        "speed",
                        "kb_ids",
                        "models",
                        "stream_pcm",
                    ):
                        if key in data:
                            session_cfg[key] = data[key]
                    # 兼容客户端切换自定义音色时未显式清空默认 system_model_id，或切换系统音色时未清零 voice_id
                    if data.get("voice_id") and "system_model_id" not in data:
                        session_cfg["system_model_id"] = None
                    elif data.get("system_model_id") and "voice_id" not in data:
                        session_cfg["voice_id"] = None
                    pcm_buffer.clear()
                    await send_json_safe({"type": "ready"})
                elif cmd == "interrupt":
                    pcm_buffer.clear()
                    await cancel_active_turn(notify_abort=True)
                elif cmd == "speech_end":
                    pcm_snapshot = bytes(pcm_buffer)
                    pcm_buffer.clear()
                    if not pcm_snapshot:
                        continue
                    await cancel_active_turn(notify_abort=False)
                    turn_counter += 1
                    wav_bytes = _pcm16_to_wav(pcm_snapshot)
                    active_turn_task = asyncio.create_task(run_turn(turn_counter, wav_bytes, None))
                elif cmd == "text_turn":
                    text = str(data.get("text") or "").strip()
                    pcm_buffer.clear()
                    if not text:
                        continue
                    await cancel_active_turn(notify_abort=False)
                    turn_counter += 1
                    active_turn_task = asyncio.create_task(run_turn(turn_counter, None, text))
        except WebSocketDisconnect:
            pass
        finally:
            if revoke_watcher is not None and not revoke_watcher.done():
                revoke_watcher.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await revoke_watcher
            await cancel_active_turn(notify_abort=False)
