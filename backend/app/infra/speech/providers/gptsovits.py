"""GPT-SoVITS HTTP 真流式推理适配器（遵循 TtsAdapter 协议）：

按 GPT-SoVITS `api_v2.py` 流式协议调用 `/set_gpt_weights`、`/set_sovits_weights` 与 `/tts`：
- 启用 `streaming_mode=2`（流式分块）+ `media_type="wav"`（`api_v2.py` 首包带 44 字节 WAV 采样率头，
  后续所有分片自动切换为 `raw` 原始 PCM 字节流，兼顾真流式直出与自动采样率识别）；
- 使用 `chunk_size=4096`（约 64ms @ 32kHz）避免 64KB HTTP 分块攒包延迟；
- 按端点复用常驻 HTTP 连接池并通过 `EndpointCircuitBreaker` 短时熔断；
- 端点锁仅覆盖权重切换临界区（`/set_gpt_weights` + `/set_sovits_weights`），流式 `/tts` 期间释放以支持多句并发。
"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from pathlib import Path
import threading
from weakref import WeakKeyDictionary

import httpx

from ..audio_codec import SpeechProviderError
from ..http_client import EndpointCircuitBreaker, LocalSpeechHttpClient
from ..package_registry import GptSovitsVoiceAssets, find_gptsovits_voice_assets, is_gptsovits_dir_ready
from .base import TtsRequest

_UNHEALTHY_COOLDOWN_SECONDS = 30.0
_STREAM_CHUNK_BYTES = 4096  # ~64ms @ 32kHz mono s16le，避免大块 HTTP 缓冲抬高 TTFA
_state_lock = threading.Lock()
_gptsovits_circuit_breaker = EndpointCircuitBreaker(
    failure_threshold=1,
    cooldown_seconds=_UNHEALTHY_COOLDOWN_SECONDS,
)
_loaded_weights_by_endpoint: dict[str, tuple[str, str]] = {}
_endpoint_locks_by_loop: WeakKeyDictionary[asyncio.AbstractEventLoop, dict[str, asyncio.Lock]] = WeakKeyDictionary()


def reset_gptsovits_endpoint_state() -> None:
    """重置端点健康熔断器与已加载权重缓存（主要用于单测隔离）。"""
    _gptsovits_circuit_breaker.reset()
    with _state_lock:
        _loaded_weights_by_endpoint.clear()
        _endpoint_locks_by_loop.clear()


def _get_endpoint_lock(base_url: str) -> asyncio.Lock:
    """按事件循环与 base_url 获取互斥锁，仅用于串行保护权重切换临界区。"""
    loop = asyncio.get_running_loop()
    with _state_lock:
        locks = _endpoint_locks_by_loop.get(loop)
        if locks is None:
            locks = {}
            _endpoint_locks_by_loop[loop] = locks
        lock = locks.get(base_url)
        if lock is None:
            lock = asyncio.Lock()
            locks[base_url] = lock
        return lock


class GptSovitsTtsAdapter:
    """对接单个 GPT-SoVITS `api_v2.py` 端点的流式 TtsAdapter 实现。"""

    media_type = "audio/wav"

    def __init__(
        self,
        *,
        base_url: str,
        voice_dir: Path,
        api_token: str = "",
        connect_timeout: float = 3.0,
        read_timeout: float = 180.0,
        streaming_mode: int = 2,
        transport: httpx.AsyncBaseTransport | None = None,
        circuit_breaker: EndpointCircuitBreaker | None = None,
    ) -> None:
        self._base_url = base_url.strip().rstrip("/")
        self._voice_dir = voice_dir
        self._streaming_mode = max(0, min(3, int(streaming_mode)))
        self._http = LocalSpeechHttpClient(
            base_url=self._base_url,
            service_name="GPT-SoVITS",
            api_token=api_token,
            connect_timeout=connect_timeout,
            read_timeout=read_timeout,
            write_timeout=30.0,
            pool_timeout=connect_timeout,
            transport=transport,
            circuit_breaker=circuit_breaker or _gptsovits_circuit_breaker,
        )

    @property
    def name(self) -> str:
        return f"gpt-sovits:{self._base_url}"

    def is_available(self) -> bool:
        return self._http.is_available() and is_gptsovits_dir_ready(self._voice_dir)

    async def _ensure_weights_loaded(self, client: httpx.AsyncClient, assets: GptSovitsVoiceAssets) -> None:
        desired = (str(assets.gpt_weights), str(assets.sovits_weights))
        with _state_lock:
            if _loaded_weights_by_endpoint.get(self._base_url) == desired:
                return

        async with _get_endpoint_lock(self._base_url):
            with _state_lock:
                if _loaded_weights_by_endpoint.get(self._base_url) == desired:
                    return

            for endpoint, param_key, weight_path in (
                ("/set_gpt_weights", "weights_path", desired[0]),
                ("/set_sovits_weights", "weights_path", desired[1]),
            ):
                await self._http.get(
                    endpoint,
                    params={param_key: weight_path},
                    client=client,
                    error_prefix="GPT-SoVITS 切换权重失败",
                )

            with _state_lock:
                _loaded_weights_by_endpoint[self._base_url] = desired

    async def prewarm(self) -> None:
        """预加载当前音色对应的 GPT/SoVITS 权重至推理服务，避免首轮合成冷启动阻塞。"""
        assets = find_gptsovits_voice_assets(self._voice_dir)
        async with self._http.open_client() as client:
            await self._ensure_weights_loaded(client, assets)

    async def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        assets = find_gptsovits_voice_assets(self._voice_dir)
        payload: dict[str, object] = {
            "text": request.text,
            "text_lang": "zh",
            "prompt_lang": assets.ref_lang,
            "prompt_text": assets.ref_text,
            "speed_factor": request.speed,
            "media_type": "wav",
            "streaming_mode": self._streaming_mode,
            "batch_size": 1,
            "parallel_infer": True,
            "text_split_method": "cut5",
            "fragment_interval": 0.15,
        }
        if assets.ref_audio is not None:
            payload["ref_audio_path"] = str(assets.ref_audio)

        try:
            async with self._http.open_client() as client:
                await self._ensure_weights_loaded(client, assets)
                async for chunk in self._http.stream_post(
                    "/tts",
                    json=payload,
                    chunk_size=_STREAM_CHUNK_BYTES,
                    client=client,
                    error_prefix="GPT-SoVITS 合成失败",
                    empty_audio_message="GPT-SoVITS 未返回任何音频数据",
                ):
                    yield chunk
        except SpeechProviderError:
            if self._http.circuit_breaker.is_open(self._base_url):
                with _state_lock:
                    _loaded_weights_by_endpoint.pop(self._base_url, None)
            raise
