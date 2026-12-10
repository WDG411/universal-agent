"""百炼 DashScope TTS 策略适配器：接入统一的 TtsAdapter / TtsFallbackChain 抽象。"""

from __future__ import annotations

from collections.abc import AsyncGenerator, Awaitable, Callable
from contextlib import aclosing

from ..audio_codec import SpeechProviderError
from ..dashscope import DashScopeSpeech
from .base import TtsRequest


class DashScopeTtsAdapter:
    """将 DashScopeSpeech 语音合成流封装为标准 TtsAdapter，支持可选的配额/错误观察回调。"""

    def __init__(
        self,
        provider: DashScopeSpeech,
        *,
        model: str,
        voice: str | None = None,
        on_error: Callable[[SpeechProviderError], Awaitable[None]] | None = None,
        on_complete: Callable[[int], Awaitable[None]] | None = None,
    ) -> None:
        self._provider = provider
        self._model = model
        self._voice = voice
        self._on_error = on_error
        self._on_complete = on_complete

    @property
    def name(self) -> str:
        return f"dashscope:{self._model}"

    @property
    def media_type(self) -> str:
        return "audio/mpeg"

    def is_available(self) -> bool:
        return bool(self._model)

    async def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        try:
            stream = self._provider.synthesize(self._model, self._voice, request.text, speed=request.speed)
            async with aclosing(stream):
                async for chunk in stream:
                    yield chunk
        except SpeechProviderError as exc:
            if self._on_error is not None:
                await self._on_error(exc)
            raise
        else:
            if request.text and self._on_complete is not None:
                await self._on_complete(len(request.text))


__all__ = ["DashScopeTtsAdapter"]
