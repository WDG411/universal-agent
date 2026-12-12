"""语音合成与语音识别策略接口（TtsAdapter / AsrAdapter）、提供方注册表与通用首帧探测降级链。"""

from __future__ import annotations

from collections.abc import AsyncGenerator, Callable, Sequence
from contextlib import aclosing
from dataclasses import dataclass
from pathlib import Path
from typing import Protocol

from app.core.logging import get_logger

from ..audio_codec import SpeechEmptyAudioError, SpeechProviderError

logger = get_logger(__name__)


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
    """语音合成策略接口（Strategy Seam）：不同引擎（Edge / Sherpa-ONNX / GPT-SoVITS / Qwen3-TTS / DashScope）实现同一契约。"""

    @property
    def name(self) -> str: ...

    @property
    def media_type(self) -> str: ...

    def is_available(self) -> bool: ...

    def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]: ...


class AsrAdapter(Protocol):
    """语音识别策略接口（Strategy Seam）：与 TtsAdapter 对称，统一本地/云端 ASR 引擎契约。"""

    @property
    def name(self) -> str: ...

    def is_available(self) -> bool: ...

    async def transcribe(self, audio: bytes, *, language: str | None = None) -> str: ...


AsrAdapterBuilder = Callable[[], AsrAdapter]
SystemTtsPlanBuilder = Callable[[str, str | None], tuple[list[TtsAdapter], str]]
SelfOwnedTtsPlanBuilder = Callable[[Path, str | None], tuple[list[TtsAdapter], str]]


class AsrProviderRegistry:
    """ASR 引擎注册表：按 model_id 精确分发，不做跨引擎静默回退。"""

    def __init__(self) -> None:
        self._builders: dict[str, AsrAdapterBuilder] = {}

    def register(self, model_id: str, builder: AsrAdapterBuilder) -> None:
        key = model_id.strip()
        if not key:
            raise ValueError("ASR model_id 不能为空")
        self._builders[key] = builder

    def has(self, model_id: str) -> bool:
        return model_id in self._builders

    def model_ids(self) -> tuple[str, ...]:
        return tuple(self._builders.keys())

    def resolve(self, model_id: str) -> AsrAdapter | None:
        builder = self._builders.get(model_id)
        if builder is None:
            return None
        return builder()


@dataclass(frozen=True, slots=True)
class _SystemTtsRegistration:
    name: str
    matcher: Callable[[str], bool]
    builder: SystemTtsPlanBuilder


class TtsAdapterFactory:
    """TTS 策略工厂与注册表：按系统音色匹配器或自有音色 model_id 精确分发，禁止跨音色静默降级。"""

    def __init__(self) -> None:
        self._system_registrations: list[_SystemTtsRegistration] = []
        self._self_owned_builders: dict[str, SelfOwnedTtsPlanBuilder] = {}

    def register_system_voice(
        self,
        name: str,
        matcher: Callable[[str], bool],
        builder: SystemTtsPlanBuilder,
    ) -> None:
        self._system_registrations = [
            reg for reg in self._system_registrations if reg.name != name
        ]
        self._system_registrations.append(
            _SystemTtsRegistration(name=name, matcher=matcher, builder=builder)
        )

    def register_self_owned(self, model_id: str, builder: SelfOwnedTtsPlanBuilder) -> None:
        key = model_id.strip()
        if not key:
            raise ValueError("自有音色 model_id 不能为空")
        self._self_owned_builders[key] = builder

    def resolve_system_voice(
        self,
        system_model_id: str,
        text: str | None,
    ) -> tuple[list[TtsAdapter], str] | None:
        for reg in self._system_registrations:
            if reg.matcher(system_model_id):
                return reg.builder(system_model_id, text)
        return None

    def resolve_self_owned(
        self,
        model_id: str,
        runtime_dir: Path,
        text: str | None,
    ) -> tuple[list[TtsAdapter], str] | None:
        builder = self._self_owned_builders.get(model_id)
        if builder is None:
            return None
        return builder(runtime_dir, text)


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

    按顺序尝试可用适配器（仅用于同音色多端点场景），探测到首帧音频即透传流；若首帧失败或空流，自动关闭当前流并切换到下一个可用端点。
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
