# 出站 HTTP SSRF 防护：连接层异步/同步 DNS 解析全 IP 公网校验 + IP 固定（防 DNS Rebinding）+ 禁止重定向。

from __future__ import annotations

import asyncio
import ipaddress
import socket
from typing import Any
from urllib.parse import urlsplit

import httpx

from app.core.config import settings

_BLOCKED_HOST_SUFFIXES = (".localhost", ".local", ".internal")
_CGNAT_NET = ipaddress.ip_network("100.64.0.0/10")


def _normalize_ip(raw: str) -> ipaddress.IPv4Address | ipaddress.IPv6Address:
    ip = ipaddress.ip_address(raw)
    if isinstance(ip, ipaddress.IPv6Address) and ip.ipv4_mapped is not None:
        return ip.ipv4_mapped
    return ip


def validate_public_ip(raw: str, *, allow_private_in_debug: bool = True) -> None:
    """校验单个 IP 地址为合法公网可路由地址（调试模式下按需放行回环与私有内网，始终阻断 CGNAT/保留地址）。"""
    ip = _normalize_ip(raw)
    if isinstance(ip, ipaddress.IPv4Address) and ip in _CGNAT_NET:
        raise ValueError(f"不允许出站访问保留或 CGNAT IP（{ip}）")
    if ip.is_global:
        return
    if (
        allow_private_in_debug
        and settings.app.debug
        and (ip.is_loopback or ip.is_private)
        and not (ip.is_link_local or ip.is_multicast or ip.is_unspecified or ip.is_reserved)
    ):
        return
    raise ValueError(f"不允许出站访问非公网 IP（{ip}）")


def _normalize_and_check_host(raw_host: str, *, allow_private_in_debug: bool = True) -> tuple[str, bool]:
    host = raw_host.strip().lower().rstrip(".")
    if not host:
        raise ValueError("目标主机名不能为空")
    try:
        ipaddress.ip_address(host)
    except ValueError:
        if (not allow_private_in_debug or not settings.app.debug) and (
            host == "localhost" or host.endswith(_BLOCKED_HOST_SUFFIXES)
        ):
            raise ValueError(f"生产环境不允许出站访问本地或内网域名（{host}）")
        return host, False
    validate_public_ip(host, allow_private_in_debug=allow_private_in_debug)
    return host, True


def validate_outbound_host(raw_host: str, port: int, *, allow_private_in_debug: bool = True) -> str:
    """同步校验非 HTTP 出站目标（如 SMTP）的主机名与全部 DNS 解析 IP，返回首个已校验 IP。"""
    host, is_literal_ip = _normalize_and_check_host(raw_host, allow_private_in_debug=allow_private_in_debug)
    if is_literal_ip:
        return host
    infos = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
    return _extract_verified_ip(infos, host, allow_private_in_debug=allow_private_in_debug)


async def validate_outbound_host_async(raw_host: str, port: int, *, allow_private_in_debug: bool = True) -> str:
    """异步校验非 HTTP 出站目标（如 SMTP）的主机名与全部 DNS 解析 IP，返回首个已校验 IP。"""
    host, is_literal_ip = _normalize_and_check_host(raw_host, allow_private_in_debug=allow_private_in_debug)
    if is_literal_ip:
        return host
    loop = asyncio.get_running_loop()
    infos = await loop.getaddrinfo(host, port, type=socket.SOCK_STREAM)
    return _extract_verified_ip(infos, host, allow_private_in_debug=allow_private_in_debug)


def validate_outbound_url(url: str, *, allow_private_in_debug: bool = True) -> tuple[str, str, int]:
    """校验出站 URL 协议、主机名及字面量 IP，返回 (scheme, host, port)。"""
    parts = urlsplit(url)
    scheme = (parts.scheme or "").lower()
    if scheme not in ("http", "https"):
        raise ValueError("仅允许 http 或 https 出站协议")
    if parts.username is not None or parts.password is not None:
        raise ValueError("出站 URL 不允许包含用户名或密码")
    host = (parts.hostname or "").strip().lower().rstrip(".")
    if not host:
        raise ValueError("出站 URL 缺少有效主机名")

    port = parts.port or (443 if scheme == "https" else 80)

    try:
        ipaddress.ip_address(host)
    except ValueError:
        if (not allow_private_in_debug or not settings.app.debug) and (
            host == "localhost" or host.endswith(_BLOCKED_HOST_SUFFIXES)
        ):
            raise ValueError(f"生产环境不允许出站访问本地或内网域名（{host}）")
    else:
        validate_public_ip(host, allow_private_in_debug=allow_private_in_debug)

    return scheme, host, port


def _extract_verified_ip(
    infos: list[tuple[Any, ...]],
    host: str,
    *,
    allow_private_in_debug: bool = True,
) -> str:
    if not infos:
        raise ValueError(f"无法解析目标主机名：{host}")
    first_ip: str | None = None
    for info in infos:
        sockaddr = info[4]
        raw_ip = str(sockaddr[0])
        validate_public_ip(raw_ip, allow_private_in_debug=allow_private_in_debug)
        if first_ip is None:
            first_ip = raw_ip
    assert first_ip is not None
    return first_ip


def _pin_request_to_ip(request: httpx.Request, orig_host: str, verified_ip: str) -> httpx.Request:
    """将请求连接目标固定到已校验 IP，同时保留原始 Host 头与 TLS SNI，消除 DNS Rebinding 时间窗。"""
    try:
        ipaddress.ip_address(orig_host)
        return request
    except ValueError:
        pass

    pinned_url = request.url.copy_with(host=verified_ip)
    headers = httpx.Headers(request.headers)
    if "host" not in headers:
        default_port = 443 if request.url.scheme == "https" else 80
        host_header = orig_host if request.url.port in (None, default_port) else f"{orig_host}:{request.url.port}"
        headers["host"] = host_header

    extensions = dict(request.extensions)
    if request.url.scheme == "https":
        # httpcore 1.x 将 sni_hostname 直接作为 server_hostname: str 传入 start_tls，不能传 bytes。
        extensions["sni_hostname"] = orig_host.encode("idna").decode("ascii")

    return httpx.Request(
        method=request.method,
        url=pinned_url,
        headers=headers,
        stream=request.stream,
        extensions=extensions,
    )


class SafeAsyncHTTPTransport(httpx.AsyncHTTPTransport):
    """带连接层 DNS 全 IP 公网校验与 IP 固定的异步 HTTP Transport。"""

    def __init__(self, *args: Any, allow_private_in_debug: bool = True, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        self._allow_private_in_debug = allow_private_in_debug

    async def handle_async_request(self, request: httpx.Request) -> httpx.Response:
        try:
            _scheme, host, port = validate_outbound_url(
                str(request.url), allow_private_in_debug=self._allow_private_in_debug,
            )
            loop = asyncio.get_running_loop()
            infos = await loop.getaddrinfo(host, port, type=socket.SOCK_STREAM)
            verified_ip = _extract_verified_ip(
                infos, host, allow_private_in_debug=self._allow_private_in_debug,
            )
        except (ValueError, OSError) as exc:
            raise httpx.ConnectError(f"出站安全校验拦截请求：{exc}", request=request) from exc

        pinned = _pin_request_to_ip(request, host, verified_ip)
        return await super().handle_async_request(pinned)


class SafeSyncHTTPTransport(httpx.HTTPTransport):
    """带连接层 DNS 全 IP 公网校验与 IP 固定的同步 HTTP Transport。"""

    def __init__(self, *args: Any, allow_private_in_debug: bool = True, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        self._allow_private_in_debug = allow_private_in_debug

    def handle_request(self, request: httpx.Request) -> httpx.Response:
        try:
            _scheme, host, port = validate_outbound_url(
                str(request.url), allow_private_in_debug=self._allow_private_in_debug,
            )
            infos = socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)
            verified_ip = _extract_verified_ip(
                infos, host, allow_private_in_debug=self._allow_private_in_debug,
            )
        except (ValueError, OSError) as exc:
            raise httpx.ConnectError(f"出站安全校验拦截请求：{exc}", request=request) from exc

        pinned = _pin_request_to_ip(request, host, verified_ip)
        return super().handle_request(pinned)


def create_safe_async_client(
    *,
    timeout: httpx.Timeout | float = 60.0,
    allow_private_in_debug: bool = True,
    **kwargs: Any,
) -> httpx.AsyncClient:
    """构造禁止重定向且具备连接层 SSRF 防护的异步 httpx 客户端。"""
    kwargs.pop("follow_redirects", None)
    kwargs.pop("transport", None)
    return httpx.AsyncClient(
        timeout=timeout,
        follow_redirects=False,
        transport=SafeAsyncHTTPTransport(allow_private_in_debug=allow_private_in_debug),
        **kwargs,
    )


def create_safe_sync_client(
    *,
    timeout: httpx.Timeout | float = 60.0,
    allow_private_in_debug: bool = True,
    **kwargs: Any,
) -> httpx.Client:
    """构造禁止重定向且具备连接层 SSRF 防护的同步 httpx 客户端。"""
    kwargs.pop("follow_redirects", None)
    kwargs.pop("transport", None)
    return httpx.Client(
        timeout=timeout,
        follow_redirects=False,
        transport=SafeSyncHTTPTransport(allow_private_in_debug=allow_private_in_debug),
        **kwargs,
    )
