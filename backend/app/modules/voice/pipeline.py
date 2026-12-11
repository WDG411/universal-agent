"""统一语音对话流水线（VoiceTurnPipeline）：

将「输入解析（文本 / ASR）→ ChatService 流消费 → 可插拔断句策略 → 并发有序 TTS（Semaphore + 有序 Drainer）→ 合规拦截级联取消」
收敛为传输协议无关的深模块，由 WebSocket 与 SSE 薄适配器各自实现 VoiceTransportAdapter 协议。
"""

from __future__ import annotations

import asyncio
from collections.abc import Callable
from contextlib import aclosing, suppress
from dataclasses import dataclass, field
import re
from typing import Any, Protocol
from uuid import UUID

from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.speech.pcm_decoder import PCM_STREAM_MEDIA_TYPE, StreamingPcmDecoder
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.service import ChatService

from .schemas import PlaybackRequest
from .service import VoiceService

logger = get_logger(__name__)

CODE_BLOCK_RE = re.compile(r"```[\s\S]*?```")
_SOURCE_LINK_RE = re.compile(r"\[[^\]\n]+\]\(#source-[^)]+\)")
_MD_LINK_RE = re.compile(r"!?\[([^\]\n]+)\]\([^)]+\)")
_BARE_URL_RE = re.compile(r"https?://\S+")
_MD_PREFIX_RE = re.compile(r"(?m)^[ \t]{0,3}(?:#{1,6}[ \t]+|>[ \t]?|[*+-][ \t]+)")
_MD_TABLE_SEP_RE = re.compile(r"(?m)^[ \t]*\|?[:\-| \t]+\|?[ \t]*$")
_EMOJI_RE = re.compile(
    "["
    "\U0001F300-\U0001FAFF"
    "\U00002600-\U000027BF"
    "\U0000FE00-\U0000FE0F"
    "\U0000200D"
    "]+",
)

_SENTENCE_END_RE = re.compile(r"[。！？!?；;\n]|\.(?=\s)")
_FIRST_CLAUSE_RE = re.compile(r"[，,、：:。！？!?；;\n]|\.(?=\s)")
_COMMA_RE = re.compile(r"[，,、：:]")


def has_spoken_chars(text: str) -> bool:
    return any(ch.isalnum() for ch in text)


def clean_spoken_fragment(raw: str) -> str:
    cleaned = CODE_BLOCK_RE.sub(" 代码见文字回复。 ", raw)
    cleaned = _SOURCE_LINK_RE.sub("", cleaned)
    cleaned = _MD_LINK_RE.sub(r"\1", cleaned)
    cleaned = _BARE_URL_RE.sub(" 链接见文字 ", cleaned)
    cleaned = _MD_TABLE_SEP_RE.sub(" ", cleaned)
    cleaned = _MD_PREFIX_RE.sub("", cleaned)
    cleaned = _EMOJI_RE.sub("", cleaned)
    cleaned = (
        cleaned.replace("**", "")
        .replace("*", "")
        .replace("`", "")
        .replace("~", "")
        .replace("|", " ")
    )
    return " ".join(cleaned.split()).strip()


class SentenceSplitter(Protocol):
    """流式断句策略协议（Strategy Seam）。"""

    def feed(self, chunk: str) -> list[str]: ...

    def flush(self) -> list[str]: ...


class StandardSentenceSplitter:
    """标准流式断句策略：按句末标点切分完整短句，兼顾韵律自然度与吞吐。"""

    _MIN_SENTENCE_CHARS = 10
    _MAX_CHUNK_CHARS = 140

    def __init__(self) -> None:
        self._full = ""
        self._cursor = 0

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
            tail = CODE_BLOCK_RE.sub(" 代码见文字回复。", self._full[self._cursor:])
            self._full = self._full[:self._cursor] + tail
        remaining = self._full[self._cursor:]
        if not remaining:
            return []

        sentences: list[str] = []
        consumed = 0
        for match in _SENTENCE_END_RE.finditer(remaining):
            end_idx = match.end()
            cleaned = clean_spoken_fragment(remaining[consumed:end_idx])
            if len(cleaned) >= self._MIN_SENTENCE_CHARS or (flush and cleaned):
                sentences.append(cleaned)
                consumed = end_idx

        if not flush and len(remaining) - consumed >= self._MAX_CHUNK_CHARS:
            cleaned = clean_spoken_fragment(remaining[consumed:consumed + self._MAX_CHUNK_CHARS])
            if cleaned:
                sentences.append(cleaned)
            consumed += self._MAX_CHUNK_CHARS

        if flush and consumed < len(remaining):
            tail = clean_spoken_fragment(remaining[consumed:])
            if tail and has_spoken_chars(tail):
                sentences.append(tail)
            consumed = len(remaining)

        self._cursor += consumed
        return sentences


class FastSentenceSplitter:
    """低延迟流式断句策略：首句遇标点满 4 字或无标点满 16 字即刻触发 TTS，显著降低首字发声延迟（TTFA）。"""

    _FIRST_CLAUSE_MIN_CHARS = 4
    _FIRST_CLAUSE_HARD_CHARS = 16
    _NEXT_SENTENCE_MIN_CHARS = 8
    _LONG_COMMA_SPLIT_CHARS = 24
    _MAX_CHUNK_CHARS = 80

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
            tail = CODE_BLOCK_RE.sub(" 代码见文字回复。", self._full[self._cursor:])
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

            if self._emitted_count == 0:
                m = _FIRST_CLAUSE_RE.search(slice_text)
                if m is not None and m.end() <= self._FIRST_CLAUSE_HARD_CHARS + 4:
                    cleaned = clean_spoken_fragment(slice_text[:m.end()])
                    if has_spoken_chars(cleaned) and (len(cleaned) >= self._FIRST_CLAUSE_MIN_CHARS or flush):
                        sentences.append(cleaned)
                        self._emitted_count += 1
                        consumed += m.end()
                        continue
                if not flush and len(slice_text) >= self._FIRST_CLAUSE_HARD_CHARS:
                    cut = self._FIRST_CLAUSE_HARD_CHARS
                    if cut < len(slice_text) and _SENTENCE_END_RE.match(slice_text[cut]):
                        cut += 1
                    cleaned = clean_spoken_fragment(slice_text[:cut])
                    if has_spoken_chars(cleaned):
                        sentences.append(cleaned)
                        self._emitted_count += 1
                    consumed += cut
                    continue

            m = _SENTENCE_END_RE.search(slice_text)
            if m is not None:
                cleaned = clean_spoken_fragment(slice_text[:m.end()])
                if has_spoken_chars(cleaned) and (len(cleaned) >= self._NEXT_SENTENCE_MIN_CHARS or flush):
                    sentences.append(cleaned)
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
                        sentences.append(cleaned)
                        self._emitted_count += 1
                        consumed += cm.end()
                        continue

            if not flush and len(slice_text) >= self._MAX_CHUNK_CHARS:
                cleaned = clean_spoken_fragment(slice_text[:self._MAX_CHUNK_CHARS])
                if has_spoken_chars(cleaned):
                    sentences.append(cleaned)
                    self._emitted_count += 1
                consumed += self._MAX_CHUNK_CHARS
                continue

            break

        if flush and consumed < len(remaining):
            tail = clean_spoken_fragment(remaining[consumed:])
            if has_spoken_chars(tail):
                sentences.append(tail)
                self._emitted_count += 1
            consumed = len(remaining)

        self._cursor += consumed
        return sentences


@dataclass(frozen=True, slots=True)
class VoiceTurnInput:
    """单轮语音对话的不可变输入值对象。"""

    user_id: int
    thread_id: UUID
    asr_model_id: str
    voice_id: UUID | None
    system_model_id: str | None
    speed: float
    kb_ids: list[UUID] = field(default_factory=list)
    models: dict[str, str] = field(default_factory=dict)
    audio_bytes: bytes | None = None
    text: str | None = None
    stream_pcm: bool = False
    skip_tts: bool = False
    max_tts_concurrency: int = 2


class VoiceTransportAdapter(Protocol):
    """传输层适配协议（Adapter Seam）：屏蔽 WebSocket 二进制帧与 SSE 文本帧的编码差异。"""

    async def on_transcript(self, text: str) -> None: ...

    async def on_chat_event(self, event: str, data: dict[str, Any]) -> None: ...

    async def on_audio_frame(self, seq: int, media_type: str, audio: bytes) -> None: ...

    async def on_audio_error(self, seq: int, message: str) -> None: ...

    async def on_audio_abort(self) -> None: ...

    async def on_compliance_violation(self, data: dict[str, Any]) -> None: ...

    async def on_error(self, code: str, message: str) -> None: ...

    async def on_done(self, status: str, payload: dict[str, Any] | None = None) -> None: ...


class VoiceTurnPipeline:
    """单轮语音对话核心编排管道：解耦传输帧格式、断句策略与并发有序 TTS 调度。"""

    def __init__(
        self,
        *,
        voice_service: VoiceService,
        chat_service: ChatService,
        splitter_factory: Callable[[], SentenceSplitter] = StandardSentenceSplitter,
        stop_on_compliance_violation: bool = False,
        stop_on_chat_error: bool = False,
        default_error_code: str = "VOICE_CHAT_ERROR",
    ) -> None:
        self._voice_service = voice_service
        self._chat_service = chat_service
        self._splitter_factory = splitter_factory
        self._stop_on_compliance_violation = stop_on_compliance_violation
        self._stop_on_chat_error = stop_on_chat_error
        self._default_error_code = default_error_code

    async def execute(self, turn: VoiceTurnInput, adapter: VoiceTransportAdapter) -> None:
        """执行完整的一轮语音交互，保证音频帧严格按句序发出并在中断/违规时级联取消在途合成。"""
        user_text = await self._resolve_user_text(turn, adapter)
        if user_text is None:
            return
        await adapter.on_transcript(user_text)

        tts_sem = asyncio.Semaphore(max(1, turn.max_tts_concurrency))
        tts_entries: list[
            tuple[int, asyncio.Queue[tuple[str, bytes] | Exception | None], asyncio.Task[None]]
        ] = []
        tts_cancelled = False
        splitter = self._splitter_factory()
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
                    if turn.stream_pcm and StreamingPcmDecoder.supports_media_type(media_type):
                        decoder = StreamingPcmDecoder(media_type)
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
                            logger.warning("流式语音单句合成失败", seq=seq, reason=str(item))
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
                            if self._stop_on_compliance_violation:
                                break
                            continue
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
                            if self._stop_on_chat_error:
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
            logger.exception("流式语音主链路异常", thread_id=str(turn.thread_id))
            await _cancel_tts()
            await adapter.on_error(self._default_error_code, "语音对话处理失败，请重试")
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


__all__ = [
    "CODE_BLOCK_RE",
    "FastSentenceSplitter",
    "SentenceSplitter",
    "StandardSentenceSplitter",
    "VoiceTransportAdapter",
    "VoiceTurnInput",
    "VoiceTurnPipeline",
    "clean_spoken_fragment",
    "has_spoken_chars",
]
