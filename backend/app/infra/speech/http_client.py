"""本地独立语音推理 HTTP 客户端与端点熔断器。

统一封装本地 GPU TTS（Qwen3-TTS）、本地 GPU ASR（Qwen3-ASR）与 GPT-SoVITS 适配器的：
- 按事件循环与 `base_url` 共享的进程级 `httpx.AsyncClient(trust_env=False)` 连接池（支持测试 `transport` 注入与关闭/重置钩子）；
- 可选 Bearer Token 鉴权头与统一 connect/read/write/pool 超时配置；
- 统一网络/HTTP 错误映射（`SpeechProviderError` / `SpeechEmptyAudioError`）；
- 线程安全的 `EndpointCircuitBreaker`（连续 N 次传输/5xx 失败后熔断、冷却期自动半开、成功即复位）。
"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator, Callable
from contextlib import asynccontextmanager
import threading
import time
from typing import Any
from weakref import WeakKeyDictionary

import httpx

from app.core.logging import get_logger

from .audio_codec import SpeechEmptyAudioError, SpeechProviderError

logger = get_logger(__name__)

_ORIGINAL_ASYNC_CLIENT = httpx.AsyncClient
_SHARED_POOL_LIMITS = httpx.Limits(max_connections=32, max_keepalive_connections=16)
_shared_pool_lock = threading.Lock()
_shared_clients_by_loop: WeakKeyDictionary[
    asyncio.AbstractEventLoop,
    dict[tuple[str, float | None, float | None, float | None, float | None], httpx.AsyncClient],
] = WeakKeyDictionary()


def _get_shared_async_client(base_url: str, timeout: httpx.Timeout) -> httpx.AsyncClient:
    """按当前事件循环、base_url 与超时档位获取或创建进程级共享 httpx.AsyncClient 连接池。"""
    loop = asyncio.get_running_loop()
    pool_key = (base_url, timeout.connect, timeout.read, timeout.write, timeout.pool)
    with _shared_pool_lock:
        clients = _shared_clients_by_loop.get(loop)
        if clients is None:
            clients = {}
            _shared_clients_by_loop[loop] = clients
        client = clients.get(pool_key)
        if client is None or getattr(client, "is_closed", False):
            client = httpx.AsyncClient(
                timeout=timeout,
                trust_env=False,
                limits=_SHARED_POOL_LIMITS,
            )
            clients[pool_key] = client
        return client


async def close_shared_speech_http_clients() -> None:
    """关闭当前事件循环内所有共享的本地语音 HTTP 连接池（应用停机或测试收尾调用）。"""
    try:
        loop = asyncio.get_running_loop()
    except RuntimeError:
        return
    with _shared_pool_lock:
        clients = _shared_clients_by_loop.pop(loop, None)
    if not clients:
        return
    for client in clients.values():
        if not getattr(client, "is_closed", False):
            try:
                await client.aclose()
            except Exception as exc:  # noqa: BLE001
                logger.debug("关闭共享语音 HTTP 客户端失败", error=str(exc))


def reset_shared_speech_http_clients() -> None:
    """清空共享连接池索引（用于单元测试隔离）。"""
    with _shared_pool_lock:
        _shared_clients_by_loop.clear()


class EndpointCircuitBreaker:
    """按端点（base_url）隔离的轻量级熔断器：连续 N 次传输或 5xx 异常后进入冷却期，成功即复位。"""

    def __init__(
        self,
        *,
        failure_threshold: int = 3,
        cooldown_seconds: float = 30.0,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        if failure_threshold < 1:
            raise ValueError("failure_threshold must be >= 1")
        if cooldown_seconds < 0:
            raise ValueError("cooldown_seconds must be >= 0")
        self._failure_threshold = failure_threshold
        self._cooldown_seconds = cooldown_seconds
        self._clock = clock
        self._lock = threading.Lock()
        self._failure_counts: dict[str, int] = {}
        self._open_until: dict[str, float] = {}

    def is_open(self, endpoint: str) -> bool:
        key = endpoint.strip().rstrip("/")
        if not key:
            return False
        now = self._clock()
        with self._lock:
            until = self._open_until.get(key)
            if until is None:
                return False
            if until <= now:
                self._open_until.pop(key, None)
                return False
            return True

    def record_success(self, endpoint: str) -> None:
        key = endpoint.strip().rstrip("/")
        if not key:
            return
        with self._lock:
            self._failure_counts.pop(key, None)
            self._open_until.pop(key, None)

    def record_failure(self, endpoint: str) -> bool:
        """记录一次传输/5xx 失败；若达到阈值并打开熔断器则返回 True。"""
        key = endpoint.strip().rstrip("/")
        if not key:
            return False
        now = self._clock()
        with self._lock:
            count = self._failure_counts.get(key, 0) + 1
            if count >= self._failure_threshold:
                self._failure_counts[key] = 0
                self._open_until[key] = now + self._cooldown_seconds
                return True
            self._failure_counts[key] = count
            return False

    def failure_count(self, endpoint: str) -> int:
        key = endpoint.strip().rstrip("/")
        with self._lock:
            return self._failure_counts.get(key, 0)

    def reset(self, endpoint: str | None = None) -> None:
        with self._lock:
            if endpoint is None:
                self._failure_counts.clear()
                self._open_until.clear()
            else:
                key = endpoint.strip().rstrip("/")
                self._failure_counts.pop(key, None)
                self._open_until.pop(key, None)


class LocalSpeechHttpClient:
    """本地自托管语音推理服务的共享 HTTP 传输客户端。"""

    def __init__(
        self,
        *,
        base_url: str,
        service_name: str,
        unconfigured_message: str = "",
        api_token: str = "",
        connect_timeout: float = 3.0,
        read_timeout: float = 60.0,
        write_timeout: float = 10.0,
        pool_timeout: float = 5.0,
        transport: httpx.AsyncBaseTransport | None = None,
        circuit_breaker: EndpointCircuitBreaker | None = None,
    ) -> None:
        self._base_url = base_url.strip().rstrip("/")
        self._service_name = service_name
        self._unconfigured_message = unconfigured_message or f"未配置{service_name}服务地址"
        self._api_token = api_token.strip()
        self._timeout = httpx.Timeout(
            connect=connect_timeout,
            read=read_timeout,
            write=write_timeout,
            pool=pool_timeout,
        )
        self._transport = transport
        self._circuit_breaker = circuit_breaker or EndpointCircuitBreaker()
        self._client: httpx.AsyncClient | None = None

    @property
    def base_url(self) -> str:
        return self._base_url

    @property
    def circuit_breaker(self) -> EndpointCircuitBreaker:
        return self._circuit_breaker

    def is_available(self) -> bool:
        return bool(self._base_url) and not self._circuit_breaker.is_open(self._base_url)

    def build_headers(self, extra: dict[str, str] | None = None) -> dict[str, str]:
        headers: dict[str, str] = dict(extra) if extra else {}
        if self._api_token:
            headers["Authorization"] = f"Bearer {self._api_token}"
        return headers

    def _create_async_client(self) -> httpx.AsyncClient:
        return httpx.AsyncClient(
            timeout=self._timeout,
            trust_env=False,
            transport=self._transport,
        )

    async def __aenter__(self) -> LocalSpeechHttpClient:
        if self._client is None or getattr(self._client, "is_closed", False):
            self._client = self._create_async_client()
        return self

    async def __aexit__(self, *args: object) -> None:
        await self.aclose()

    async def aclose(self) -> None:
        client = self._client
        self._client = None
        if client is not None and not getattr(client, "is_closed", False):
            await client.aclose()

    @asynccontextmanager
    async def open_client(self) -> AsyncGenerator[httpx.AsyncClient, None]:
        """优先复用显式打开的客户端或按 base_url 共享的进程级连接池；注入自定义 transport 或测试替身时使用临时客户端。"""
        if self._client is not None and not getattr(self._client, "is_closed", False):
            yield self._client
            return
        if self._transport is None and self._base_url and httpx.AsyncClient is _ORIGINAL_ASYNC_CLIENT:
            yield _get_shared_async_client(self._base_url, self._timeout)
            return
        async with self._create_async_client() as client:
            yield client

    def _ensure_ready(self) -> None:
        if not self._base_url:
            raise SpeechProviderError(self._unconfigured_message)
        if self._circuit_breaker.is_open(self._base_url):
            raise SpeechProviderError(f"{self._service_name} 服务暂不可达：{self._base_url}")

    def _build_url(self, path: str) -> str:
        normalized = path if path.startswith("/") else f"/{path}"
        return f"{self._base_url}{normalized}"

    def _record_transport_failure(self, exc: Exception) -> None:
        tripped = self._circuit_breaker.record_failure(self._base_url)
        if tripped:
            logger.warning(
                "本地语音推理端点连续异常，触发短时熔断",
                service=self._service_name,
                endpoint=self._base_url,
                reason=str(exc),
            )

    def _raise_for_status(self, status_code: int, detail: str, *, error_prefix: str) -> None:
        if status_code < 400:
            return
        if status_code >= 500:
            self._record_transport_failure(RuntimeError(f"HTTP {status_code}"))
        cleaned = detail.strip()[:300]
        raise SpeechProviderError(
            f"{error_prefix}（HTTP {status_code}）：{cleaned or 'upstream error'}"
        )

    async def get(
        self,
        path: str,
        *,
        params: dict[str, Any] | None = None,
        headers: dict[str, str] | None = None,
        client: httpx.AsyncClient | None = None,
        error_prefix: str | None = None,
    ) -> httpx.Response:
        self._ensure_ready()
        url = self._build_url(path)
        merged_headers = self.build_headers(headers)
        prefix = error_prefix or f"{self._service_name} 请求失败"

        try:
            if client is not None:
                response = await client.get(url, params=params, headers=merged_headers)
            else:
                async with self.open_client() as scoped:
                    response = await scoped.get(url, params=params, headers=merged_headers)
        except (httpx.ConnectError, httpx.ConnectTimeout) as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"{self._service_name} 服务暂不可达：{self._base_url}") from exc
        except httpx.TimeoutException as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"{self._service_name} 请求超时：{exc}") from exc
        except httpx.HTTPError as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"无法连接{self._service_name}服务：{exc}") from exc

        if response.status_code >= 400:
            detail = getattr(response, "text", "")
            self._raise_for_status(response.status_code, str(detail), error_prefix=prefix)

        self._circuit_breaker.record_success(self._base_url)
        return response

    async def post_json(
        self,
        path: str,
        *,
        files: Any = None,
        data: Any = None,
        json: Any = None,
        headers: dict[str, str] | None = None,
        client: httpx.AsyncClient | None = None,
        error_prefix: str | None = None,
    ) -> dict[str, Any]:
        self._ensure_ready()
        url = self._build_url(path)
        merged_headers = self.build_headers(headers)
        prefix = error_prefix or f"{self._service_name} 请求失败"

        post_kwargs: dict[str, Any] = {"headers": merged_headers}
        if files is not None:
            post_kwargs["files"] = files
        if data is not None:
            post_kwargs["data"] = data
        if json is not None:
            post_kwargs["json"] = json

        try:
            if client is not None:
                response = await client.post(url, **post_kwargs)
            else:
                async with self.open_client() as scoped:
                    response = await scoped.post(url, **post_kwargs)
        except (httpx.ConnectError, httpx.ConnectTimeout) as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"无法连接{self._service_name}服务：{exc}") from exc
        except httpx.TimeoutException as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"{self._service_name} 请求超时：{exc}") from exc
        except httpx.HTTPError as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"无法连接{self._service_name}服务：{exc}") from exc

        if response.status_code != 200:
            detail = getattr(response, "text", "")
            self._raise_for_status(response.status_code, str(detail), error_prefix=prefix)

        self._circuit_breaker.record_success(self._base_url)
        try:
            payload = response.json()
        except ValueError as exc:
            raise SpeechProviderError(f"{self._service_name} 返回格式异常") from exc
        if not isinstance(payload, dict):
            raise SpeechProviderError(f"{self._service_name} 返回格式异常")
        return payload

    async def stream_post(
        self,
        path: str,
        *,
        json: dict[str, Any],
        headers: dict[str, str] | None = None,
        chunk_size: int = 16_384,
        client: httpx.AsyncClient | None = None,
        error_prefix: str | None = None,
        empty_audio_message: str | None = None,
    ) -> AsyncGenerator[bytes, None]:
        self._ensure_ready()
        url = self._build_url(path)
        merged_headers = self.build_headers(headers)
        prefix = error_prefix or f"{self._service_name} 合成失败"
        emitted = False

        async def _iter_with(active_client: httpx.AsyncClient) -> AsyncGenerator[bytes, None]:
            nonlocal emitted
            async with active_client.stream(
                "POST", url, json=json, headers=merged_headers,
            ) as response:
                if response.status_code >= 400:
                    raw_err = await response.aread()
                    detail = raw_err.decode("utf-8", errors="replace")
                    self._raise_for_status(response.status_code, detail, error_prefix=prefix)
                self._circuit_breaker.record_success(self._base_url)
                async for chunk in response.aiter_bytes(chunk_size=chunk_size):
                    if chunk:
                        emitted = True
                        yield chunk

        try:
            if client is not None:
                async for chunk in _iter_with(client):
                    yield chunk
            else:
                async with self.open_client() as scoped:
                    async for chunk in _iter_with(scoped):
                        yield chunk
        except SpeechProviderError:
            raise
        except (httpx.ConnectError, httpx.ConnectTimeout) as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"{self._service_name} 服务暂不可达：{self._base_url}") from exc
        except httpx.TimeoutException as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"{self._service_name} 请求超时：{exc}") from exc
        except httpx.HTTPError as exc:
            self._record_transport_failure(exc)
            raise SpeechProviderError(f"无法连接{self._service_name}服务：{exc}") from exc

        if not emitted:
            raise SpeechEmptyAudioError(empty_audio_message or f"{self._service_name} 未返回任何音频数据")
