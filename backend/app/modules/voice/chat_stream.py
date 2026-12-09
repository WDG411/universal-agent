"""单连接后端直推流式语音对话编排器（POST /api/voice/chat/stream）：

将原先「上传转写 → SSE 文字流 → 前端逐句二次 HTTP 拉音频」的三段多往返链路，
收口为单条 SSE 连接：ASR 转写 → voice_graph 单跳流式生成 → 后端同进程按句并发合成并直推 audio_chunk 音频帧。
原生兼容现有 VPS-A / Debian Nginx 反代（无需 WebSocket 升级头），且客户端中断连接时自动级联取消 LLM 与在途 TTS。
"""

from __future__ import annotations

import asyncio
import base64
from collections.abc import AsyncGenerator
from contextlib import aclosing, suppress
import json
import re
from typing import Any
from uuid import UUID

from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.service import ChatService

from .schemas import PlaybackRequest
from .service import VoiceService

logger = get_logger(__name__)

_MIN_SENTENCE_CHARS = 10
_MAX_CHUNK_CHARS = 140
_SENTENCE_END_RE = re.compile(r"[。！？!?；;\n]|\.(?=\s)")
_CODE_BLOCK_RE = re.compile(r"```[\s\S]*?```")
_SOURCE_LINK_RE = re.compile(r"\[[^\]\n]+\]\(#source-[^)]+\)")
_MD_LINK_RE = re.compile(r"!?\[([^\]\n]+)\]\([^)]+\)")
_MD_PREFIX_RE = re.compile(r"(?m)^[ \t]{0,3}(?:#{1,6}[ \t]+|>[ \t]?|[*+-][ \t]+)")


def _clean_spoken_fragment(raw: str) -> str:
    cleaned = _CODE_BLOCK_RE.sub(" 代码见文字回复。 ", raw)
    cleaned = _SOURCE_LINK_RE.sub("", cleaned)
    cleaned = _MD_LINK_RE.sub(r"\1", cleaned)
    cleaned = _MD_PREFIX_RE.sub("", cleaned)
    cleaned = cleaned.replace("**", "").replace("*", "").replace("`", "").replace("~", "")
    return " ".join(cleaned.split()).strip()


class BackendSentenceBuffer:
    """后端流式断句缓冲区：边收 LLM Token 边切分适合立即合成 TTS 的完整短句。"""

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
            tail = _CODE_BLOCK_RE.sub(" 代码见文字回复。", self._full[self._cursor:])
            self._full = self._full[:self._cursor] + tail
        remaining = self._full[self._cursor:]
        if not remaining:
            return []

        sentences: list[str] = []
        consumed = 0
        for match in _SENTENCE_END_RE.finditer(remaining):
            end_idx = match.end()
            cleaned = _clean_spoken_fragment(remaining[consumed:end_idx])
            if len(cleaned) >= _MIN_SENTENCE_CHARS or (flush and cleaned):
                sentences.append(cleaned)
                consumed = end_idx

        if not flush and len(remaining) - consumed >= _MAX_CHUNK_CHARS:
            cleaned = _clean_spoken_fragment(remaining[consumed:consumed + _MAX_CHUNK_CHARS])
            if cleaned:
                sentences.append(cleaned)
            consumed += _MAX_CHUNK_CHARS

        if flush and consumed < len(remaining):
            tail = _clean_spoken_fragment(remaining[consumed:])
            if tail and any(ch.isalnum() for ch in tail):
                sentences.append(tail)
            consumed = len(remaining)

        self._cursor += consumed
        return sentences


def _encode_sse(event: str, data: dict[str, Any]) -> str:
    return f"event: {event}\ndata: {json.dumps(data, ensure_ascii=False)}\n\n"


async def stream_voice_chat_sse(
    *,
    user_id: int,
    thread_id: UUID,
    audio_bytes: bytes | None = None,
    text: str | None = None,
    asr_model_id: str,
    voice_id: UUID | None,
    system_model_id: str | None,
    speed: float,
    kb_ids: list[UUID],
    models: dict[str, str],
    voice_service: VoiceService,
    chat_service: ChatService,
) -> AsyncGenerator[str, None]:
    """单连接执行：ASR 转写（或复用语义打断已转写文本）-> voice_graph 流式生成 -> 后端并发按句 TTS 推送音频帧。"""
    if text is not None and text.strip():
        user_text = text.strip()
    elif audio_bytes is not None:
        try:
            transcription = await voice_service.transcribe(user_id, asr_model_id, audio_bytes)
        except ApplicationError as exc:
            yield _encode_sse("error", {"code": exc.code, "message": exc.message})
            yield _encode_sse("done", {"status": "error"})
            return
        user_text = transcription.text.strip()
    else:
        user_text = ""
    if not user_text:
        yield _encode_sse("error", {"code": "VOICE_EMPTY_TRANSCRIPT", "message": "没有识别到清晰的语音，请再说一次"})
        yield _encode_sse("done", {"status": "error"})
        return

    yield _encode_sse("transcript", {"text": user_text})

    out_queue: asyncio.Queue[str | None] = asyncio.Queue()
    tts_sem = asyncio.Semaphore(2)
    tts_tasks: list[tuple[int, asyncio.Task[tuple[str, bytes] | None]]] = []
    tts_cancelled = False
    sentence_buf = BackendSentenceBuffer()
    next_seq = 0

    async def _synthesize_sentence(sentence: str) -> tuple[str, bytes] | None:
        async with tts_sem:
            payload = PlaybackRequest(
                voice_id=voice_id,
                system_model_id=system_model_id,
                speed=speed,
                text=sentence,
            )
            stream, media_type = await voice_service.preview(user_id, payload)
            chunks: list[bytes] = []
            async with aclosing(stream):
                async for part in stream:
                    chunks.append(part)
            return media_type, b"".join(chunks)

    def _schedule_sentence(sentence: str) -> None:
        nonlocal next_seq
        if tts_cancelled:
            return
        seq = next_seq
        next_seq += 1
        task = asyncio.create_task(_synthesize_sentence(sentence))
        tts_tasks.append((seq, task))

    async def _cancel_all_tts() -> None:
        nonlocal tts_cancelled
        tts_cancelled = True
        for _, task in tts_tasks:
            if not task.done():
                task.cancel()
        for _, task in tts_tasks:
            with suppress(asyncio.CancelledError, Exception):
                await task
        tts_tasks.clear()

    async def _drain_audio_in_order() -> None:
        idx = 0
        while True:
            if tts_cancelled:
                return
            if idx < len(tts_tasks):
                seq, task = tts_tasks[idx]
                idx += 1
                try:
                    result = await task
                except asyncio.CancelledError:
                    return
                except Exception as exc:  # noqa: BLE001
                    logger.warning("流式语音单句合成失败", seq=seq, reason=str(exc))
                    safe_msg = exc.message if isinstance(exc, ApplicationError) else "语音合成失败"
                    await out_queue.put(_encode_sse("audio_error", {"seq": seq, "message": safe_msg}))
                    continue
                if tts_cancelled or result is None:
                    return
                media_type, raw_audio = result
                if raw_audio:
                    await out_queue.put(
                        _encode_sse(
                            "audio_chunk",
                            {
                                "seq": seq,
                                "media_type": media_type,
                                "audio_b64": base64.b64encode(raw_audio).decode("ascii"),
                            },
                        )
                    )
            elif chat_finished.is_set():
                return
            else:
                await asyncio.sleep(0.02)

    chat_finished = asyncio.Event()

    async def _run_chat() -> None:
        try:
            chat_req = ChatStreamRequest(
                thread_id=thread_id,
                message=user_text,
                kb_ids=kb_ids,
                models=models,  # type: ignore[arg-type]
                voice_mode=True,
            )
            done_payload: dict[str, object] | None = None
            async with chat_service.prepare_run(user_id, chat_req) as (execution, thread, prepared):
                async with aclosing(chat_service.stream_run(execution, thread, prepared)) as events:
                    async for ev in events:
                        if ev.event == "compliance_violation":
                            await _cancel_all_tts()
                            await out_queue.put(_encode_sse("audio_abort", {}))
                            await out_queue.put(_encode_sse(ev.event, dict(ev.data)))
                            continue
                        if ev.event == "token":
                            content = ev.data.get("content")
                            if isinstance(content, str) and content:
                                for sentence in sentence_buf.feed(content):
                                    _schedule_sentence(sentence)
                        elif ev.event == "done":
                            for tail in sentence_buf.flush():
                                _schedule_sentence(tail)
                            done_payload = dict(ev.data)
                            break
                        await out_queue.put(_encode_sse(ev.event, dict(ev.data)))
            if done_payload is not None:
                chat_finished.set()
                # 已释放 RunGate 锁，再等有序音频帧全部推完后发最终 done
                await audio_drainer
                await out_queue.put(_encode_sse("done", done_payload))
                return
        except ApplicationError as exc:
            await _cancel_all_tts()
            await out_queue.put(_encode_sse("error", {"code": exc.code, "message": exc.message}))
            await out_queue.put(_encode_sse("done", {"status": "error"}))
        except asyncio.CancelledError:
            await _cancel_all_tts()
            raise
        except Exception:  # noqa: BLE001
            logger.exception("流式语音对话主链路异常", thread_id=str(thread_id))
            await _cancel_all_tts()
            await out_queue.put(_encode_sse("error", {"code": "VOICE_CHAT_ERROR", "message": "语音对话处理失败，请重试"}))
            await out_queue.put(_encode_sse("done", {"status": "error"}))
        finally:
            chat_finished.set()
            await out_queue.put(None)

    audio_drainer = asyncio.create_task(_drain_audio_in_order())
    chat_runner = asyncio.create_task(_run_chat())

    try:
        while True:
            frame = await out_queue.get()
            if frame is None:
                break
            yield frame
    finally:
        for task in (chat_runner, audio_drainer):
            if not task.done():
                task.cancel()
        await _cancel_all_tts()
        for task in (chat_runner, audio_drainer):
            with suppress(asyncio.CancelledError, Exception):
                await task
