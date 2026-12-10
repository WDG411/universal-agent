"""语音合成策略接口（TtsAdapter）与通用首帧探测降级链（TtsFallbackChain）。"""

from __future__ import annotations

from collections.abc import AsyncGenerator, Sequence
from contextlib import aclosing
from dataclasses import dataclass
from typing import Protocol

from app.core.logging import get_logger

from ..audio_codec import SpeechProviderError

logger = get_logger(__name__)


class SpeechEmptyAudioError(SpeechProviderError):
    """TTS 引擎正常结束但未产出任何音频帧。"""


@dataclass(frozen=True, slots=True)
class TtsRequest:
    """统一的语音合成入参值对象。"""

    text: str
    speed: float = 1.0


@dataclass(frozen=True, slots=True)
class TtsStreamResult:
    """语音合成结果：流式音频生成器与对应 MIME 类型。"""

    stream: AsyncGenerator[bytes, None]
    media_type: str


class TtsAdapter(Protocol):
    """语音合成策略接口（Strategy Seam）：不同引擎（Edge / Sherpa-ONNX / GPT-SoVITS / DashScope）实现同一契约。"""

    @property
    def name(self) -> str: ...

    @property
    def media_type(self) -> str: ...

    def is_available(self) -> bool: ...

    def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]: ...


async def _prepend_first_chunk(
    first: bytes,
    rest: AsyncGenerator[bytes, None],
) -> AsyncGenerator[bytes, None]:
    yield first
    async with aclosing(rest):
        async for chunk in rest:
            yield chunk


class TtsFallbackChain:
    """通用 TTS 首帧探测与自动降级责任链（Chain of Responsibility）：

    按顺序尝试可用适配器，探测到首帧音频即透传流；若首帧失败或空流，自动关闭当前流并无缝降级到下一个可用适配器。
    """

    def __init__(self, adapters: Sequence[TtsAdapter]) -> None:
        if not adapters:
            raise ValueError("TtsFallbackChain 至少需要一个 TtsAdapter")
        self._adapters = tuple(adapters)

    async def synthesize(self, request: TtsRequest) -> TtsStreamResult:
        last_error: SpeechProviderError | None = None
        available = [adapter for adapter in self._adapters if adapter.is_available()]
        candidates = available if available else list(self._adapters[:1])

        for index, adapter in enumerate(candidates):
            stream = adapter.synthesize(request)
            try:
                first = await anext(stream)
            except (SpeechProviderError, StopAsyncIteration) as exc:
                await stream.aclose()
                if isinstance(exc, SpeechProviderError):
                    last_error = exc
                has_next = index + 1 < len(candidates)
                if has_next:
                    logger.warning(
                        "TTS 引擎首帧不可用，自动降级至下一个备选引擎",
                        primary=adapter.name,
                        fallback=candidates[index + 1].name,
                        reason=str(exc),
                    )
                    continue
                if last_error is not None:
                    raise last_error from exc
                raise SpeechEmptyAudioError("未收到语音音频，请重试") from exc
            return TtsStreamResult(
                stream=_prepend_first_chunk(first, stream),
                media_type=adapter.media_type,
            )

        if last_error is not None:
            raise last_error
        raise SpeechProviderError("未找到可用的语音合成引擎")
