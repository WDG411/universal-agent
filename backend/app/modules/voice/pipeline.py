"""统一语音对话流水线（VoiceTurnPipeline）：

将「输入解析（文本 / ASR）→ ChatService 流消费 → 可插拔断句策略（ClauseSplitter）→
并发有序 TTS（Semaphore + AudioDecodePolicy + 有序 Drainer）→ 合规拦截级联取消」
收敛为传输协议无关的深模块，由 WebSocket、SSE 与 LiveKit WebRTC 共享。
"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncIterator, Callable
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

# 20ms @ 24kHz s16le mono = 480 samples * 2 bytes = 960 bytes（与 LiveKit 音频帧粒度对齐）
_WEBRTC_PCM_MIN_EMIT_BYTES = 960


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


@dataclass(frozen=True, slots=True)
class ClauseSplitterConfig:
    """参数化流式切句器配置：统一覆盖标准、低延迟与 WebRTC 极速三种切分档位。"""

    sentence_min_chars: int = 10
    max_chunk_chars: int = 140
    first_clause_min_chars: int | None = None
    first_clause_hard_chars: int | None = None
    first_clause_punct_slack: int = 0
    long_comma_split_chars: int | None = None


STANDARD_SPLITTER_CONFIG = ClauseSplitterConfig(
    sentence_min_chars=10,
    max_chunk_chars=140,
)
FAST_SPLITTER_CONFIG = ClauseSplitterConfig(
    first_clause_min_chars=4,
    first_clause_hard_chars=16,
    first_clause_punct_slack=4,
    sentence_min_chars=8,
    long_comma_split_chars=24,
    max_chunk_chars=80,
)
WEBRTC_SPLITTER_CONFIG = ClauseSplitterConfig(
    first_clause_min_chars=4,
    first_clause_hard_chars=12,
    first_clause_punct_slack=3,
    sentence_min_chars=6,
    long_comma_split_chars=18,
    max_chunk_chars=64,
)


class ClauseSplitter:
    """统一参数化流式断句器：屏蔽代码块、Markdown 噪声并按配置档位切分口语分句。"""

    def __init__(self, config: ClauseSplitterConfig = STANDARD_SPLITTER_CONFIG) -> None:
        self._config = config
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

        cfg = self._config
        clauses: list[str] = []
        consumed = 0

        while True:
            slice_text = remaining[consumed:]
            if not slice_text:
                break

            if (
                self._emitted_count == 0
                and cfg.first_clause_hard_chars is not None
                and cfg.first_clause_min_chars is not None
            ):
                m = _FIRST_CLAUSE_RE.search(slice_text)
                if m is not None and m.end() <= cfg.first_clause_hard_chars + cfg.first_clause_punct_slack:
                    cleaned = clean_spoken_fragment(slice_text[:m.end()])
                    if has_spoken_chars(cleaned) and (len(cleaned) >= cfg.first_clause_min_chars or flush):
                        clauses.append(cleaned)
                        self._emitted_count += 1
                        consumed += m.end()
                        continue
                if not flush and len(slice_text) >= cfg.first_clause_hard_chars:
                    cut = cfg.first_clause_hard_chars
                    if cut < len(slice_text) and _SENTENCE_END_RE.match(slice_text[cut]):
                        cut += 1
                    cleaned = clean_spoken_fragment(slice_text[:cut])
                    if has_spoken_chars(cleaned):
                        clauses.append(cleaned)
                        self._emitted_count += 1
                    consumed += cut
                    continue

            matched_sentence = False
            for idx, m in enumerate(_SENTENCE_END_RE.finditer(slice_text)):
                cleaned = clean_spoken_fragment(slice_text[:m.end()])
                if has_spoken_chars(cleaned) and (len(cleaned) >= cfg.sentence_min_chars or flush):
                    clauses.append(cleaned)
                    self._emitted_count += 1
                    consumed += m.end()
                    matched_sentence = True
                    break
                if idx == 0 and not has_spoken_chars(cleaned):
                    consumed += m.end()
                    matched_sentence = True
                    break
            if matched_sentence:
                continue

            if cfg.long_comma_split_chars is not None and len(slice_text) >= cfg.long_comma_split_chars:
                cm = _COMMA_RE.search(slice_text, cfg.sentence_min_chars)
                if cm is not None:
                    cleaned = clean_spoken_fragment(slice_text[:cm.end()])
                    if has_spoken_chars(cleaned):
                        clauses.append(cleaned)
                        self._emitted_count += 1
                        consumed += cm.end()
                        continue

            if not flush and len(slice_text) >= cfg.max_chunk_chars:
                cleaned = clean_spoken_fragment(slice_text[:cfg.max_chunk_chars])
                if has_spoken_chars(cleaned):
                    clauses.append(cleaned)
                    self._emitted_count += 1
                consumed += cfg.max_chunk_chars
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


class StandardSentenceSplitter(ClauseSplitter):
    """标准流式断句策略：按句末标点切分完整短句，兼顾韵律自然度与吞吐。"""

    def __init__(self) -> None:
        super().__init__(STANDARD_SPLITTER_CONFIG)


class FastSentenceSplitter(ClauseSplitter):
    """低延迟流式断句策略：首句遇标点满 4 字或无标点满 16 字即刻触发 TTS，显著降低首字发声延迟（TTFA）。"""

    def __init__(self) -> None:
        super().__init__(FAST_SPLITTER_CONFIG)


class WebRtcClauseSplitter(ClauseSplitter):
    """WebRTC 专用极速断句器：首句满 4 字遇任意标点或无标点满 12 字即刻触发流式 TTS。"""

    def __init__(self) -> None:
        super().__init__(WEBRTC_SPLITTER_CONFIG)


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


class AudioSink(Protocol):
    """单句音频输出接收端协议，将解码策略与下游有序队列解耦。"""

    async def emit(self, media_type: str, audio: bytes) -> None: ...


class AudioDecodePolicy(Protocol):
    """TTS 音频流解码与发送策略协议（Strategy Seam）。"""

    async def decode_stream(
        self,
        *,
        stream: AsyncIterator[bytes],
        media_type: str,
        turn: VoiceTurnInput,
        sink: AudioSink,
        is_cancelled: Callable[[], bool],
    ) -> None: ...


class ClassicAudioDecodePolicy:
    """经典 WS/SSE 解码策略：按 turn.stream_pcm 决定实时 PCM 解码或整句合包输出。"""

    async def decode_stream(
        self,
        *,
        stream: AsyncIterator[bytes],
        media_type: str,
        turn: VoiceTurnInput,
        sink: AudioSink,
        is_cancelled: Callable[[], bool],
    ) -> None:
        if turn.stream_pcm and StreamingPcmDecoder.supports_media_type(media_type):
            decoder = StreamingPcmDecoder(media_type)
            async with aclosing(stream):
                async for part in stream:
                    if is_cancelled():
                        return
                    for pcm_chunk in await asyncio.to_thread(decoder.feed, part):
                        await sink.emit(PCM_STREAM_MEDIA_TYPE, pcm_chunk)
            if not is_cancelled():
                for pcm_chunk in await asyncio.to_thread(decoder.flush):
                    await sink.emit(PCM_STREAM_MEDIA_TYPE, pcm_chunk)
            return

        chunks: list[bytes] = []
        async with aclosing(stream):
            async for part in stream:
                if is_cancelled():
                    return
                chunks.append(part)
        merged = b"".join(chunks)
        if merged and not is_cancelled():
            await sink.emit(media_type, merged)


class StreamingPcmDecodePolicy:
    """WebRTC 全流式解码策略：20ms 粒度实时解码 PCM；非支持格式亦零合包直推。"""

    def __init__(self, *, min_emit_bytes: int = _WEBRTC_PCM_MIN_EMIT_BYTES) -> None:
        self._min_emit_bytes = max(2, min_emit_bytes)

    async def decode_stream(
        self,
        *,
        stream: AsyncIterator[bytes],
        media_type: str,
        turn: VoiceTurnInput,
        sink: AudioSink,
        is_cancelled: Callable[[], bool],
    ) -> None:
        del turn
        if StreamingPcmDecoder.supports_media_type(media_type):
            decoder = StreamingPcmDecoder(
                media_type,
                min_emit_bytes=self._min_emit_bytes,
            )
            async with aclosing(stream):
                async for part in stream:
                    if is_cancelled():
                        return
                    for pcm_chunk in await asyncio.to_thread(decoder.feed, part):
                        await sink.emit(PCM_STREAM_MEDIA_TYPE, pcm_chunk)
            if not is_cancelled():
                for pcm_chunk in await asyncio.to_thread(decoder.flush):
                    await sink.emit(PCM_STREAM_MEDIA_TYPE, pcm_chunk)
            return

        async with aclosing(stream):
            async for part in stream:
                if is_cancelled():
                    return
                if part:
                    await sink.emit(media_type, part)


class _QueueAudioSink:
    __slots__ = ("_queue",)

    def __init__(self, queue: asyncio.Queue[tuple[str, bytes] | Exception | None]) -> None:
        self._queue = queue

    async def emit(self, media_type: str, audio: bytes) -> None:
        await self._queue.put((media_type, audio))


class VoiceTransportAdapter(Protocol):
    """传输层适配协议（Adapter Seam）：屏蔽 WebSocket 二进制帧、SSE 文本帧与 LiveKit AudioSource 差异。"""

    async def on_transcript(self, text: str) -> None: ...

    async def on_chat_event(self, event: str, data: dict[str, Any]) -> None: ...

    async def on_audio_frame(self, seq: int, media_type: str, audio: bytes) -> None: ...

    async def on_audio_error(self, seq: int, message: str) -> None: ...

    async def on_audio_abort(self) -> None: ...

    async def on_compliance_violation(self, data: dict[str, Any]) -> None: ...

    async def on_error(self, code: str, message: str) -> None: ...

    async def on_done(self, status: str, payload: dict[str, Any] | None = None) -> None: ...


class VoiceTurnPipeline:
    """单轮语音对话核心编排管道：解耦传输帧格式、断句策略、音频解码策略与并发有序 TTS 调度。"""

    def __init__(
        self,
        *,
        voice_service: VoiceService,
        chat_service: ChatService,
        splitter_factory: Callable[[], SentenceSplitter] = StandardSentenceSplitter,
        decode_policy: AudioDecodePolicy | None = None,
        stop_on_compliance_violation: bool = False,
        stop_on_chat_error: bool = False,
        default_error_code: str = "VOICE_CHAT_ERROR",
    ) -> None:
        self._voice_service = voice_service
        self._chat_service = chat_service
        self._splitter_factory = splitter_factory
        self._decode_policy: AudioDecodePolicy = decode_policy or ClassicAudioDecodePolicy()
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

        def _is_cancelled() -> bool:
            return tts_cancelled

        async def _synthesize_clause(
            clause: str,
            out_q: asyncio.Queue[tuple[str, bytes] | Exception | None],
        ) -> None:
            sink = _QueueAudioSink(out_q)
            try:
                async with tts_sem:
                    payload = PlaybackRequest(
                        voice_id=turn.voice_id,
                        system_model_id=turn.system_model_id,
                        speed=turn.speed,
                        text=clause,
                    )
                    stream, media_type = await self._voice_service.preview(turn.user_id, payload)
                    await self._decode_policy.decode_stream(
                        stream=stream,
                        media_type=media_type,
                        turn=turn,
                        sink=sink,
                        is_cancelled=_is_cancelled,
                    )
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


class WebRtcStreamingPipeline(VoiceTurnPipeline):
    """LiveKit WebRTC 全流式轮次管线：复用 VoiceTurnPipeline，配置极速切句与 20ms PCM 解码策略。"""

    def __init__(
        self,
        *,
        voice_service: VoiceService,
        chat_service: ChatService,
    ) -> None:
        super().__init__(
            voice_service=voice_service,
            chat_service=chat_service,
            splitter_factory=WebRtcClauseSplitter,
            decode_policy=StreamingPcmDecodePolicy(min_emit_bytes=_WEBRTC_PCM_MIN_EMIT_BYTES),
            stop_on_compliance_violation=True,
            stop_on_chat_error=True,
            default_error_code="VOICE_WEBRTC_ERROR",
        )


__all__ = [
    "AudioDecodePolicy",
    "AudioSink",
    "CODE_BLOCK_RE",
    "ClassicAudioDecodePolicy",
    "ClauseSplitter",
    "ClauseSplitterConfig",
    "FAST_SPLITTER_CONFIG",
    "FastSentenceSplitter",
    "STANDARD_SPLITTER_CONFIG",
    "SentenceSplitter",
    "StandardSentenceSplitter",
    "StreamingPcmDecodePolicy",
    "VoiceTransportAdapter",
    "VoiceTurnInput",
    "VoiceTurnPipeline",
    "WEBRTC_SPLITTER_CONFIG",
    "WebRtcClauseSplitter",
    "WebRtcStreamingPipeline",
    "clean_spoken_fragment",
    "has_spoken_chars",
]
