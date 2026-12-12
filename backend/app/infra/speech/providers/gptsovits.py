"""GPT-SoVITS HTTP 推理适配器（遵循 TtsAdapter 协议）：

同时兼容：
- 本机 Windows RTX 3060 GPU 推理服务（实时高速）
- Debian 本地 CPU 推理服务（慢但可用）

按标准 GPT-SoVITS `api_v2.py` 协议调用 `/set_gpt_weights`、`/set_sovits_weights` 与 `/tts`，
并内置端点短时健康熔断缓存，避免远端本机关机时每次合成都干等连接超时。
"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from pathlib import Path
import threading
import time
from weakref import WeakKeyDictionary

import httpx

from app.core.logging import get_logger

from ..audio_codec import SpeechProviderError
from ..package_registry import GptSovitsVoiceAssets, find_gptsovits_voice_assets, is_gptsovits_dir_ready
from .base import SpeechEmptyAudioError, TtsRequest

logger = get_logger(__name__)

_UNHEALTHY_COOLDOWN_SECONDS = 30.0
_state_lock = threading.Lock()
_unhealthy_until: dict[str, float] = {}
_loaded_weights_by_endpoint: dict[str, tuple[str, str]] = {}
_endpoint_locks_by_loop: WeakKeyDictionary[asyncio.AbstractEventLoop, dict[str, asyncio.Lock]] = WeakKeyDictionary()


def reset_gptsovits_endpoint_state() -> None:
    """重置端点健康与已加载权重缓存（主要用于单测隔离）。"""
    with _state_lock:
        _unhealthy_until.clear()
        _loaded_weights_by_endpoint.clear()
        _endpoint_locks_by_loop.clear()


def _get_endpoint_lock(base_url: str) -> asyncio.Lock:
    """按事件循环与 base_url 获取互斥锁，串行保护权重切换与 /tts 合成临界区。"""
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


def _is_endpoint_cooling_down(base_url: str) -> bool:
    with _state_lock:
        until = _unhealthy_until.get(base_url, 0.0)
        if until <= time.monotonic():
            _unhealthy_until.pop(base_url, None)
            return False
        return True


def _mark_endpoint_unhealthy(base_url: str) -> None:
    with _state_lock:
        _unhealthy_until[base_url] = time.monotonic() + _UNHEALTHY_COOLDOWN_SECONDS
        _loaded_weights_by_endpoint.pop(base_url, None)


def _mark_endpoint_healthy(base_url: str) -> None:
    with _state_lock:
        _unhealthy_until.pop(base_url, None)


class GptSovitsTtsAdapter:
    """对接单个 GPT-SoVITS `api_v2.py` 端点的 TtsAdapter 实现。"""

    media_type = "audio/wav"

    def __init__(
        self,
        *,
        base_url: str,
        voice_dir: Path,
        api_token: str = "",
        connect_timeout: float = 3.0,
        read_timeout: float = 180.0,
        transport: httpx.AsyncBaseTransport | None = None,
    ) -> None:
        self._base_url = base_url.rstrip("/")
        self._voice_dir = voice_dir
        self._api_token = api_token.strip()
        self._connect_timeout = connect_timeout
        self._read_timeout = read_timeout
        self._transport = transport

    @property
    def name(self) -> str:
        return f"gpt-sovits:{self._base_url}"

    def is_available(self) -> bool:
        return bool(self._base_url) and is_gptsovits_dir_ready(self._voice_dir) and not _is_endpoint_cooling_down(self._base_url)

    def _headers(self) -> dict[str, str]:
        if not self._api_token:
            return {}
        return {"Authorization": f"Bearer {self._api_token}"}

    async def _ensure_weights_loaded(self, client: httpx.AsyncClient, assets: GptSovitsVoiceAssets) -> None:
        desired = (str(assets.gpt_weights), str(assets.sovits_weights))
        with _state_lock:
            if _loaded_weights_by_endpoint.get(self._base_url) == desired:
                return

        for endpoint, param_key, weight_path in (
            ("/set_gpt_weights", "weights_path", desired[0]),
            ("/set_sovits_weights", "weights_path", desired[1]),
        ):
            resp = await client.get(
                f"{self._base_url}{endpoint}",
                params={param_key: weight_path},
                headers=self._headers(),
            )
            if resp.status_code >= 400:
                raise SpeechProviderError(f"GPT-SoVITS 切换权重失败 ({resp.status_code})")

        with _state_lock:
            _loaded_weights_by_endpoint[self._base_url] = desired

    async def synthesize(self, request: TtsRequest) -> AsyncGenerator[bytes, None]:
        assets = find_gptsovits_voice_assets(self._voice_dir)
        timeout = httpx.Timeout(
            connect=self._connect_timeout,
            read=self._read_timeout,
            write=30.0,
            pool=self._connect_timeout,
        )
        payload: dict[str, object] = {
            "text": request.text,
            "text_lang": "zh",
            "prompt_lang": assets.ref_lang,
            "prompt_text": assets.ref_text,
            "speed_factor": request.speed,
            "media_type": "wav",
            "streaming_mode": False,
        }
        if assets.ref_audio is not None:
            payload["ref_audio_path"] = str(assets.ref_audio)

        emitted = False
        try:
            async with _get_endpoint_lock(self._base_url):
                async with httpx.AsyncClient(
                    timeout=timeout,
                    trust_env=False,
                    transport=self._transport,
                ) as client:
                    await self._ensure_weights_loaded(client, assets)
                    async with client.stream(
                        "POST",
                        f"{self._base_url}/tts",
                        json=payload,
                        headers=self._headers(),
                    ) as resp:
                        if resp.status_code >= 400:
                            body = (await resp.aread()).decode("utf-8", errors="ignore")[:200]
                            raise SpeechProviderError(f"GPT-SoVITS 合成失败 ({resp.status_code}): {body}")
                        _mark_endpoint_healthy(self._base_url)
                        async for chunk in resp.aiter_bytes(chunk_size=64 * 1024):
                            if chunk:
                                emitted = True
                                yield chunk
        except (httpx.ConnectError, httpx.ConnectTimeout) as exc:
            _mark_endpoint_unhealthy(self._base_url)
            logger.warning("GPT-SoVITS 推理端点不可达，触发短时熔断", endpoint=self._base_url, reason=str(exc))
            raise SpeechProviderError(f"GPT-SoVITS 服务暂不可达：{self._base_url}") from exc
        except httpx.HTTPError as exc:
            raise SpeechProviderError(f"GPT-SoVITS 请求异常：{exc}") from exc

        if not emitted:
            raise SpeechEmptyAudioError("GPT-SoVITS 未返回任何音频数据")
