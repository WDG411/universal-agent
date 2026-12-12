"""LiveKit WebRTC 专用全流式语音管线（独立于历史 WebSocket/SSE 批处理管道）：

全链路零整包等待：
1. 上行已由 `LiveKitRoomSession` 通过 CPU 流式 Zipformer 边说边转写，`text` 直入 LLM（0ms 二次 ASR）；
2. LLM 流式 token 经超低延迟首句切分器（首句满 4 字遇标点或满 12 字立即发声）实时触发流式 TTS；
3. 流式 TTS 字节流按 20ms（960B @ 24kHz s16le）粒度增量解码并直推 LiveKit `AudioSource`。
"""

from __future__ import annotations

import asyncio
from contextlib import aclosing, suppress
import re
from typing import Any

from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.speech.pcm_decoder import PCM_STREAM_MEDIA_TYPE, StreamingPcmDecoder
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.service import ChatService

from .pipeline import VoiceTransportAdapter, VoiceTurnInput, clean_spoken_fragment, has_spoken_chars
from .schemas import PlaybackRequest
from .service import VoiceService
from .webrtc_transport import LIVEKIT_FRAME_BYTES

logger = get_logger(__name__)

_SENTENCE_END_RE = re.compile(r"[。！？!?；;\n]|\.(?=\s)")
_FIRST_CLAUSE_RE = re.compile(r"[，,、：:。！？!?；;\n]|\.(?=\s)")
_COMMA_RE = re.compile(r"[，,、：:]")
_CODE_BLOCK_RE = re.compile(r"```[\s\S]*?```")


class WebRtcClauseSplitter:
    """WebRTC 专用极速断句器：首句满 4 字遇任意标点或无标点满 12 字即刻触发流式 TTS。"""

    _FIRST_CLAUSE_MIN_CHARS = 4
    _FIRST_CLAUSE_HARD_CHARS = 12
    _NEXT_SENTENCE_MIN_CHARS = 6
    _LONG_COMMA_SPLIT_CHARS = 18
    _MAX_CHUNK_CHARS = 64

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

        clauses: list[str] = []
        consumed = 0

        while True:
            slice_text = remaining[consumed:]
            if not slice_text:
                break

            if self._emitted_count == 0:
                m = _FIRST_CLAUSE_RE.search(slice_text)
                if m is not None and m.end() <= self._FIRST_CLAUSE_HARD_CHARS + 3:
                    cleaned = clean_spoken_fragment(slice_text[:m.end()])
                    if has_spoken_chars(cleaned) and (len(cleaned) >= self._FIRST_CLAUSE_MIN_CHARS or flush):
                        clauses.append(cleaned)
                        self._emitted_count += 1
                        consumed += m.end()
                        continue
                if not flush and len(slice_text) >= self._FIRST_CLAUSE_HARD_CHARS:
                    cut = self._FIRST_CLAUSE_HARD_CHARS
                    if cut < len(slice_text) and _SENTENCE_END_RE.match(slice_text[cut]):
                        cut += 1
                    cleaned = clean_spoken_fragment(slice_text[:cut])
                    if has_spoken_chars(cleaned):
                        clauses.append(cleaned)
                        self._emitted_count += 1
                    consumed += cut
                    continue

            m = _SENTENCE_END_RE.search(slice_text)
            if m is not None:
                cleaned = clean_spoken_fragment(slice_text[:m.end()])
                if has_spoken_chars(cleaned) and (len(cleaned) >= self._NEXT_SENTENCE_MIN_CHARS or flush):
                    clauses.append(cleaned)
                    self._emitted_count += 1
                    consumed += m.end()
                    continue
                if not has_spoken_chars(cleaned):
                    consumed += m.end()
                    continue

            if len(slice_text) >= self._LONG_COMMA_SPLIT_CHARS:
                cm = _COMMA_RE.search(slice_text, self._NEXT_SENTENCE_MIN_CHARS)
                if cm is not None:
                    cleaned = clean_spoken_fragment(slice_text[:cm.end()])
                    if has_spoken_chars(cleaned):
                        clauses.append(cleaned)
                        self._emitted_count += 1
                        consumed += cm.end()
                        continue

            if not flush and len(slice_text) >= self._MAX_CHUNK_CHARS:
                cleaned = clean_spoken_fragment(slice_text[:self._MAX_CHUNK_CHARS])
                if has_spoken_chars(cleaned):
                    clauses.append(cleaned)
                    self._emitted_count += 1
                consumed += self._MAX_CHUNK_CHARS
                continue

            break

        if flush and consumed < len(remaining):
            tail = clean_spoken_fragment(remaining[consumed:])
            if has_spoken_chars(tail):
                clauses.append(tail)
                self._emitted_count += 1
            consumed = len(remaining)

        self._cursor += consumed
        return clauses


class WebRtcStreamingPipeline:
    """LiveKit WebRTC 专用全流式轮次管线：流式转写直入 LLM，20ms 粒度实时解码推帧。"""

    def __init__(
        self,
        *,
        voice_service: VoiceService,
        chat_service: ChatService,
    ) -> None:
        self._voice_service = voice_service
        self._chat_service = chat_service

    async def execute(self, turn: VoiceTurnInput, adapter: VoiceTransportAdapter) -> None:
        user_text = await self._resolve_user_text(turn, adapter)
        if user_text is None:
            return
        await adapter.on_transcript(user_text)

        tts_sem = asyncio.Semaphore(max(1, turn.max_tts_concurrency))
        tts_entries: list[
            tuple[int, asyncio.Queue[tuple[str, bytes] | Exception | None], asyncio.Task[None]]
        ] = []
        tts_cancelled = False
        splitter = WebRtcClauseSplitter()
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
                        voice_id=turn.voice_id,
                        system_model_id=turn.system_model_id,
                        speed=turn.speed,
                        text=clause,
                    )
                    stream, media_type = await self._voice_service.preview(turn.user_id, payload)
                    if StreamingPcmDecoder.supports_media_type(media_type):
                        decoder = StreamingPcmDecoder(
                            media_type,
                            min_emit_bytes=LIVEKIT_FRAME_BYTES,
                        )
                        async with aclosing(stream):
                            async for part in stream:
                                if tts_cancelled:
                                    return
                                for pcm_chunk in await asyncio.to_thread(decoder.feed, part):
                                    await out_q.put((PCM_STREAM_MEDIA_TYPE, pcm_chunk))
                        if not tts_cancelled:
                            for pcm_chunk in await asyncio.to_thread(decoder.flush):
                                await out_q.put((PCM_STREAM_MEDIA_TYPE, pcm_chunk))
                    else:
                        async with aclosing(stream):
                            async for part in stream:
                                if tts_cancelled:
                                    return
                                if part:
                                    await out_q.put((media_type, part))
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001
                await out_q.put(exc)
            finally:
                await out_q.put(None)

        def _schedule_clause(clause: str) -> None:
            nonlocal next_seq
            if turn.skip_tts or tts_cancelled:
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
            for _, q, task in tts_entries:
                if not task.done():
                    task.cancel()
                with suppress(Exception):
                    q.put_nowait(None)
            for _, _, task in tts_entries:
                with suppress(asyncio.CancelledError, Exception):
                    await task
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
                            logger.warning("WebRTC 流式单句合成失败", seq=seq, reason=str(item))
                            safe_msg = item.message if isinstance(item, ApplicationError) else "语音合成失败"
                            await adapter.on_audio_error(seq, safe_msg)
                            break
                        media_type, raw_audio = item
                        if raw_audio:
                            await adapter.on_audio_frame(seq, media_type, raw_audio)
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
                thread_id=turn.thread_id,
                message=user_text,
                kb_ids=turn.kb_ids,
                models=turn.models,  # type: ignore[arg-type]
                voice_mode=True,
            )
            done_payload: dict[str, Any] | None = None
            async with self._chat_service.prepare_run(turn.user_id, chat_req) as run_ctx:
                events_gen = (
                    self._chat_service.stream_run(*run_ctx)
                    if isinstance(run_ctx, tuple)
                    else self._chat_service.stream_run(run_ctx)
                )
                async with aclosing(events_gen) as events:
                    async for ev in events:
                        if ev.event == "compliance_violation":
                            await _cancel_tts()
                            await adapter.on_audio_abort()
                            await adapter.on_compliance_violation(dict(ev.data))
                            break
                        if ev.event == "token":
                            content = ev.data.get("content")
                            if isinstance(content, str) and content:
                                for clause in splitter.feed(content):
                                    _schedule_clause(clause)
                            await adapter.on_chat_event(ev.event, dict(ev.data))
                        elif ev.event == "done":
                            for tail in splitter.flush():
                                _schedule_clause(tail)
                            done_payload = dict(ev.data)
                            break
                        elif ev.event == "error":
                            await adapter.on_chat_event(ev.event, dict(ev.data))
                            break
                        else:
                            await adapter.on_chat_event(ev.event, dict(ev.data))

            chat_finished.set()
            tts_notify.set()
            await drainer
            await adapter.on_done("completed", done_payload)
        except ApplicationError as exc:
            await _cancel_tts()
            await adapter.on_error(exc.code, exc.message)
            await adapter.on_done("error", None)
        except asyncio.CancelledError:
            await _cancel_tts()
            if not drainer.done():
                drainer.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await drainer
            raise
        except Exception:  # noqa: BLE001
            logger.exception("WebRTC 流式语音主链路异常", thread_id=str(turn.thread_id))
            await _cancel_tts()
            await adapter.on_error("VOICE_WEBRTC_ERROR", "语音对话处理失败，请重试")
            await adapter.on_done("error", None)
        finally:
            chat_finished.set()
            tts_notify.set()
            if not drainer.done():
                drainer.cancel()
                with suppress(asyncio.CancelledError, Exception):
                    await drainer

    async def _resolve_user_text(
        self,
        turn: VoiceTurnInput,
        adapter: VoiceTransportAdapter,
    ) -> str | None:
        if turn.text is not None and turn.text.strip():
            return turn.text.strip()
        if turn.audio_bytes:
            try:
                transcription = await self._voice_service.transcribe(
                    turn.user_id,
                    turn.asr_model_id,
                    turn.audio_bytes,
                )
            except ApplicationError as exc:
                await adapter.on_error(exc.code, exc.message)
                await adapter.on_done("error", None)
                return None
            user_text = transcription.text.strip()
        else:
            user_text = ""

        if not user_text:
            await adapter.on_error("VOICE_EMPTY_TRANSCRIPT", "没有识别到清晰的语音，请再说一次")
            await adapter.on_done("error", None)
            return None
        return user_text


__all__ = ["WebRtcClauseSplitter", "WebRtcStreamingPipeline"]
