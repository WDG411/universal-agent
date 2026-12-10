"""单连接后端直推流式语音对话编排器（POST /api/voice/chat/stream）：

作为 VoiceTurnPipeline 的薄 SSE 适配器，将语音对话流水线事件编码为标准 SSE 文本帧，
客户端中断连接时自动级联取消 LLM 与在途 TTS。
"""

from __future__ import annotations

import asyncio
import base64
from collections.abc import AsyncGenerator
from contextlib import suppress
import json
from typing import Any
from uuid import UUID

from app.modules.runs.service import ChatService

from .pipeline import (
    StandardSentenceSplitter,
    VoiceTurnInput,
    VoiceTurnPipeline,
)
from .service import VoiceService

# 向后兼容别名：保留对外导出的标准断句缓冲区类名
BackendSentenceBuffer = StandardSentenceSplitter


def _encode_sse(event: str, data: dict[str, Any]) -> str:
    return f"event: {event}\ndata: {json.dumps(data, ensure_ascii=False)}\n\n"


class _SseVoiceTransportAdapter:
    """将 VoiceTurnPipeline 回调映射为 SSE 文本帧并写入输出队列。"""

    def __init__(self, out_queue: asyncio.Queue[str | None]) -> None:
        self._out_queue = out_queue

    async def on_transcript(self, text: str) -> None:
        await self._out_queue.put(_encode_sse("transcript", {"text": text}))

    async def on_chat_event(self, event: str, data: dict[str, Any]) -> None:
        await self._out_queue.put(_encode_sse(event, data))

    async def on_audio_frame(self, seq: int, media_type: str, audio: bytes) -> None:
        await self._out_queue.put(
            _encode_sse(
                "audio_chunk",
                {
                    "seq": seq,
                    "media_type": media_type,
                    "audio_b64": base64.b64encode(audio).decode("ascii"),
                },
            )
        )

    async def on_audio_error(self, seq: int, message: str) -> None:
        await self._out_queue.put(_encode_sse("audio_error", {"seq": seq, "message": message}))

    async def on_audio_abort(self) -> None:
        await self._out_queue.put(_encode_sse("audio_abort", {}))

    async def on_compliance_violation(self, data: dict[str, Any]) -> None:
        await self._out_queue.put(_encode_sse("compliance_violation", data))

    async def on_error(self, code: str, message: str) -> None:
        await self._out_queue.put(_encode_sse("error", {"code": code, "message": message}))

    async def on_done(self, status: str, payload: dict[str, Any] | None = None) -> None:
        if payload is not None:
            await self._out_queue.put(_encode_sse("done", payload))
        elif status == "error":
            await self._out_queue.put(_encode_sse("done", {"status": "error"}))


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
    out_queue: asyncio.Queue[str | None] = asyncio.Queue()
    adapter = _SseVoiceTransportAdapter(out_queue)
    pipeline = VoiceTurnPipeline(
        voice_service=voice_service,
        chat_service=chat_service,
        splitter_factory=StandardSentenceSplitter,
        stop_on_compliance_violation=False,
        stop_on_chat_error=False,
        default_error_code="VOICE_CHAT_ERROR",
    )
    turn = VoiceTurnInput(
        user_id=user_id,
        thread_id=thread_id,
        asr_model_id=asr_model_id,
        voice_id=voice_id,
        system_model_id=system_model_id,
        speed=speed,
        kb_ids=kb_ids,
        models=models,
        audio_bytes=audio_bytes,
        text=text,
        stream_pcm=False,
        max_tts_concurrency=2,
    )

    async def _run_pipeline() -> None:
        try:
            await pipeline.execute(turn, adapter)
        finally:
            await out_queue.put(None)

    runner = asyncio.create_task(_run_pipeline())
    try:
        while True:
            frame = await out_queue.get()
            if frame is None:
                break
            yield frame
    finally:
        if not runner.done():
            runner.cancel()
            with suppress(asyncio.CancelledError, Exception):
                await runner
