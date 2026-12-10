"""阿里云百炼模型管理 API 客户端：动态拉取可用模型目录、授权范围与限流/单价元数据。"""

from __future__ import annotations

from dataclasses import dataclass
import re
from urllib.parse import urlsplit, urlunsplit

import httpx

from app.core.exceptions import ApplicationError
from app.core.outbound_guard import create_safe_async_client
from app.infra.speech import SUPPORTED_ASR_MODELS, SUPPORTED_TTS_MODELS

from .bailian_catalog import BailianModelPreset

_DATE_SNAPSHOT_SUFFIX = re.compile(r"-(?:20\d{2}-\d{2}-\d{2}|\d{4})$")
_MAX_PAGES = 20
_PAGE_SIZE = 100
_PERMISSION_PAGE_SIZE = 200
_TIMEOUT = httpx.Timeout(20.0, connect=8.0)
_FIRST_PARTY_INFERENCE_PROVIDER = "aliyun-bailian"


@dataclass(frozen=True, slots=True)
class BailianPriceEntry:
    type: str
    price: str
    price_unit: str
    price_name: str
    range_name: str


@dataclass(frozen=True, slots=True)
class BailianRemoteModel:
    model: str
    name: str
    provider: str
    capabilities: tuple[str, ...]
    features: tuple[str, ...]
    context_window: int | None
    max_input_tokens: int | None
    max_output_tokens: int | None
    prices: tuple[BailianPriceEntry, ...]
    equivalent_snapshot: str | None
    offline_time: str | None
    inference_provider: str = ""


@dataclass(frozen=True, slots=True)
class BailianModelLimit:
    model: str
    request_limit: int | None
    request_limit_period: int | None
    usage_limit: int | None
    usage_limit_field: str | None
    usage_limit_period: int | None
    workspace_request_limit: int | None
    workspace_usage_limit: int | None


def _api_root(base_url: str) -> str:
    raw = (base_url or "https://dashscope.aliyuncs.com").strip()
    parsed = urlsplit(raw)
    root_path = parsed.path.rstrip("/").removesuffix("/compatible-mode/v1").removesuffix("/api/v1")
    return urlunsplit((parsed.scheme, parsed.netloc, root_path, "", ""))


def _as_int(value: object) -> int | None:
    return value if isinstance(value, int) and not isinstance(value, bool) else None


def _parse_prices(raw_prices: object) -> tuple[BailianPriceEntry, ...]:
    if not isinstance(raw_prices, list):
        return ()
    entries: list[BailianPriceEntry] = []
    for group in raw_prices:
        if not isinstance(group, dict):
            continue
        range_name = str(group.get("range_name") or "Default")
        nested = group.get("prices")
        if not isinstance(nested, list):
            continue
        for item in nested:
            if not isinstance(item, dict):
                continue
            entries.append(BailianPriceEntry(
                type=str(item.get("type") or ""),
                price=str(item.get("price") or ""),
                price_unit=str(item.get("price_unit") or ""),
                price_name=str(item.get("price_name") or ""),
                range_name=range_name,
            ))
    return tuple(entries)


def _parse_model(item: dict[str, object]) -> BailianRemoteModel | None:
    model_id = item.get("model")
    if not isinstance(model_id, str) or not model_id.strip():
        return None
    caps = item.get("capabilities")
    feats = item.get("features")
    info = item.get("model_info") if isinstance(item.get("model_info"), dict) else {}
    offline = item.get("inference_offline_info") if isinstance(item.get("inference_offline_info"), dict) else {}
    return BailianRemoteModel(
        model=model_id.strip(),
        name=str(item.get("name") or model_id).strip(),
        provider=str(item.get("provider") or "").strip(),
        inference_provider=str(item.get("inference_provider") or "").strip(),
        capabilities=tuple(str(c) for c in caps) if isinstance(caps, list) else (),
        features=tuple(str(f) for f in feats) if isinstance(feats, list) else (),
        context_window=_as_int(info.get("context_window")),
        max_input_tokens=_as_int(info.get("max_input_tokens")),
        max_output_tokens=_as_int(info.get("max_output_tokens")),
        prices=_parse_prices(item.get("prices")),
        equivalent_snapshot=str(item["equivalent_snapshot"]) if isinstance(item.get("equivalent_snapshot"), str) else None,
        offline_time=str(offline["offline_time"]) if isinstance(offline.get("offline_time"), str) else None,
    )


def _parse_limit(item: dict[str, object]) -> BailianModelLimit | None:
    model_id = item.get("model")
    if not isinstance(model_id, str) or not model_id.strip():
        return None
    ml = item.get("model_limit") if isinstance(item.get("model_limit"), dict) else {}
    wl = item.get("workspace_limit") if isinstance(item.get("workspace_limit"), dict) else {}
    return BailianModelLimit(
        model=model_id.strip(),
        request_limit=_as_int(ml.get("request_limit")),
        request_limit_period=_as_int(ml.get("request_limit_period")),
        usage_limit=_as_int(ml.get("usage_limit")),
        usage_limit_field=str(ml["usage_limit_field"]) if isinstance(ml.get("usage_limit_field"), str) else None,
        usage_limit_period=_as_int(ml.get("usage_limit_period")),
        workspace_request_limit=_as_int(wl.get("request_limit")),
        workspace_usage_limit=_as_int(wl.get("usage_limit")),
    )


def classify_bailian_model(remote: BailianRemoteModel) -> BailianModelPreset | None:
    """将百炼远程模型元数据映射到本系统支持的模型类型。"""
    model_id = remote.model
    lower = model_id.lower()
    caps = set(remote.capabilities)

    if model_id in SUPPORTED_ASR_MODELS:
        return BailianModelPreset(model_id, "asr")
    if model_id in SUPPORTED_TTS_MODELS:
        return BailianModelPreset(model_id, "tts")

    if "TR" in caps:
        if "rerank" in lower:
            return BailianModelPreset(model_id, "rerank")
        if "embedding" in lower and "-async-" not in lower:
            return BailianModelPreset(model_id, "embedding", 1024)
        return None

    # 对话模型：具备文本生成能力，排除纯视觉OCR/生图/生视频/纯翻译/实时语音流等专用模型。
    if "TG" in caps and not ({"IG", "VG", "3D-generation", "Realtime-Omni", "Realtime-Chatting"} & caps):
        if any(token in lower for token in ("-ocr", "-mt-", "gui-plus", "deep-research", "character", "livetranslate")):
            return None
        return BailianModelPreset(model_id, "chat")
    return None


def discover_bailian_presets(
    models: list[BailianRemoteModel],
    authorized_ids: set[str],
    *,
    compatible_chat_ids: set[str] | None = None,
    speech_only: bool = False,
) -> list[tuple[BailianModelPreset, str]]:
    """筛选并去重百炼可用模型：优先保留百炼自营稳定别名，过滤第三方未开通商品、不可兼容对话模型与重复快照。"""
    all_ids = {m.model for m in models}
    discovered: list[tuple[BailianModelPreset, str]] = []
    seen: set[str] = set()

    for remote in models:
        if remote.model in seen:
            continue
        if authorized_ids and remote.model not in authorized_ids:
            continue
        if remote.offline_time:
            continue
        # 排除第三方云市场推理提供商模型（需单独开通商品，直接调用会返回 400 The product is not activated）。
        if remote.inference_provider and remote.inference_provider != _FIRST_PARTY_INFERENCE_PROVIDER:
            continue
        # 若存在不带日期后缀的稳定别名，跳过对应的日期快照，避免列表冗余。
        base_alias = _DATE_SNAPSHOT_SUFFIX.sub("", remote.model)
        if base_alias != remote.model and base_alias in all_ids:
            continue

        preset = classify_bailian_model(remote)
        if preset is None:
            continue
        if speech_only and preset.kind not in ("asr", "tts"):
            continue
        # 对话模型统一走 OpenAI compatible-mode 网关；若能拉到兼容清单，排除网关未暴露的模型（如 decision-model）。
        if preset.kind == "chat" and compatible_chat_ids and remote.model not in compatible_chat_ids:
            continue
        seen.add(remote.model)
        discovered.append((preset, remote.name or remote.model))
    return discovered


class BailianCatalogClient:
    """基于平台 API Key 的百炼模型目录、授权与限流查询客户端。"""

    def __init__(self, *, base_url: str, api_key: str) -> None:
        self._root = _api_root(base_url)
        self._headers = {
            "Authorization": f"Bearer {api_key.strip()}",
            "Content-Type": "application/json",
        }

    async def _get_json(self, client: httpx.AsyncClient, path: str, params: dict[str, object]) -> dict[str, object]:
        try:
            response = await client.get(f"{self._root}{path}", headers=self._headers, params=params)
        except httpx.RequestError as exc:
            raise ApplicationError(
                "无法连接百炼模型管理接口，请检查平台地址与网络",
                status_code=502,
                code="BAILIAN_CATALOG_UNREACHABLE",
            ) from exc
        if response.status_code in (401, 403):
            raise ApplicationError(
                "百炼拒绝模型目录请求，请检查平台 API Key 与权限",
                status_code=502,
                code="BAILIAN_CATALOG_UNAUTHORIZED",
            )
        if not response.is_success:
            raise ApplicationError(
                f"百炼模型管理接口返回异常状态（HTTP {response.status_code}）",
                status_code=502,
                code="BAILIAN_CATALOG_ERROR",
            )
        try:
            data = response.json()
        except ValueError as exc:
            raise ApplicationError("百炼模型管理接口返回了无效 JSON", status_code=502, code="BAILIAN_CATALOG_ERROR") from exc
        if not isinstance(data, dict) or data.get("success") is False:
            raise ApplicationError(
                str(data.get("message") if isinstance(data, dict) else "百炼模型管理接口调用失败"),
                status_code=502,
                code="BAILIAN_CATALOG_ERROR",
            )
        return data

    async def fetch_models(self) -> list[BailianRemoteModel]:
        models: list[BailianRemoteModel] = []
        async with create_safe_async_client(timeout=_TIMEOUT) as client:
            for page in range(1, _MAX_PAGES + 1):
                data = await self._get_json(
                    client, "/api/v1/models", {"page_no": page, "page_size": _PAGE_SIZE, "language": "zh-CN"},
                )
                output = data.get("output") if isinstance(data.get("output"), dict) else {}
                rows = output.get("models") if isinstance(output.get("models"), list) else []
                for row in rows:
                    if isinstance(row, dict) and (parsed := _parse_model(row)) is not None:
                        models.append(parsed)
                total = _as_int(output.get("total")) or len(models)
                if not rows or len(models) >= total:
                    break
        return models

    async def fetch_authorized_model_ids(self) -> set[str]:
        authorized: set[str] = set()
        async with create_safe_async_client(timeout=_TIMEOUT) as client:
            for page in range(1, _MAX_PAGES + 1):
                data = await self._get_json(
                    client,
                    "/api/v1/models/permissions",
                    {"authorization_scope": "AUTHORIZED", "page_no": page, "page_size": _PERMISSION_PAGE_SIZE},
                )
                output = data.get("output") if isinstance(data.get("output"), dict) else {}
                rows = output.get("permissions") if isinstance(output.get("permissions"), list) else []
                for row in rows:
                    if isinstance(row, dict) and isinstance(mid := row.get("model"), str) and mid.strip():
                        authorized.add(mid.strip())
                total = _as_int(output.get("total")) or len(authorized)
                if not rows or len(authorized) >= total:
                    break
        return authorized

    async def fetch_compatible_model_ids(self) -> set[str]:
        """查询 OpenAI 兼容网关实际暴露的模型 ID；端点不可用时返回空集合以便降级。"""
        async with create_safe_async_client(timeout=_TIMEOUT) as client:
            try:
                response = await client.get(f"{self._root}/compatible-mode/v1/models", headers=self._headers)
            except httpx.RequestError:
                return set()
        if not response.is_success:
            return set()
        try:
            data = response.json()
        except ValueError:
            return set()
        rows = data.get("data") if isinstance(data, dict) and isinstance(data.get("data"), list) else []
        return {
            mid.strip()
            for row in rows
            if isinstance(row, dict) and isinstance(mid := row.get("id"), str) and mid.strip()
        }

    async def fetch_limits(self) -> dict[str, BailianModelLimit]:
        limits: dict[str, BailianModelLimit] = {}
        async with create_safe_async_client(timeout=_TIMEOUT) as client:
            for page in range(1, _MAX_PAGES + 1):
                data = await self._get_json(
                    client, "/api/v1/models/limits", {"page_no": page, "page_size": _PAGE_SIZE},
                )
                output = data.get("output") if isinstance(data.get("output"), dict) else {}
                rows = output.get("quotas") if isinstance(output.get("quotas"), list) else []
                for row in rows:
                    if isinstance(row, dict) and (parsed := _parse_limit(row)) is not None:
                        limits[parsed.model] = parsed
                total = _as_int(output.get("total")) or len(limits)
                if not rows or len(limits) >= total:
                    break
        return limits
