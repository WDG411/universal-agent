# 控制台模型配置。连接密码只出现在写请求，从响应模型及校验错误中排除。

from datetime import datetime
from typing import Annotated, Any, Literal
import ipaddress
from urllib.parse import urlsplit
from uuid import UUID

from app.core.config import settings

from pydantic import (
    AnyHttpUrl,
    BaseModel,
    ConfigDict,
    Field,
    SecretStr,
    StringConstraints,
    computed_field,
    field_validator,
    model_validator,
)

from app.common.schemas import OkResponse
from app.infra.llm.roles import CatalogRole, ModelKind, ModelRoleGroup, ModelRoleOptions

ProviderName = Literal["ollama", "dashscope", "openai", "deepseek"]
SpeechModelKind = Literal["asr", "tts"]
VisionModelKind = Literal["vision"]
CatalogModelKind = ModelKind | SpeechModelKind | VisionModelKind
ModelId = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=180, pattern=r"^[\w./:-]+$")]
ModelName = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=180)]
DisplayName = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=120)]


class ModelParameters(BaseModel):
    model_config = ConfigDict(extra="forbid")

    # 上游名用于实际请求，展示名是前端标签，两者都可编辑。
    display_name: DisplayName
    upstream_name: ModelName
    platform_id: UUID
    kind: CatalogModelKind
    enabled: bool = True
    temperature: float | None = Field(default=None, ge=0, le=2)
    max_tokens: int | None = Field(default=None, gt=0, le=1_000_000)
    disable_thinking: bool = False
    dimensions: int | None = Field(default=None, gt=0, le=65536)

    @model_validator(mode="after")
    def validate_parameters(self) -> "ModelParameters":
        if (self.kind == "embedding") != (self.dimensions is not None):
            raise ValueError("仅向量模型需要设置维度")
        if self.kind != "chat" and (self.temperature is not None or self.max_tokens is not None or self.disable_thinking):
            raise ValueError("仅对话模型允许设置生成参数")
        return self


class ModelCreate(ModelParameters):
    """创建模型时由服务端生成稳定内部 ID。"""


class ModelUpdate(ModelCreate):
    id: ModelId


class ModelKey(BaseModel):
    id: ModelId
    force: bool = False


class RoleUpdate(BaseModel):
    role: CatalogRole
    model_id: ModelId


class ModelView(ModelParameters):
    model_config = ConfigDict(from_attributes=True)
    id: ModelId
    quota_total: int | None = None
    quota_used: int = 0
    quota_unit: str | None = None
    quota_reset_policy: str | None = None
    quota_expires_at: datetime | None = None
    quota_exhausted: bool = False

    @computed_field
    @property
    def quota_remaining(self) -> int | None:
        if self.quota_exhausted:
            return 0
        if self.quota_total is None:
            return None
        return max(0, self.quota_total - max(0, self.quota_used))


class PlatformParameters(BaseModel):
    # 平台保存连接和凭证，模型共享该配置。
    model_config = ConfigDict(extra="forbid")

    name: DisplayName
    provider: ProviderName
    base_url: AnyHttpUrl | None = None

    @field_validator("base_url", mode="before")
    @classmethod
    def coerce_bare_host_url(cls, value: Any) -> Any:
        """兼容用户直接粘贴无协议头的纯主机地址（如百炼 API Host），自动补全 https://。"""
        if not isinstance(value, str):
            return value
        cleaned = value.strip()
        if not cleaned:
            return None
        if "://" not in cleaned:
            return f"https://{cleaned}"
        return cleaned

    @field_validator("base_url")
    @classmethod
    def validate_base_url(cls, value: AnyHttpUrl | None) -> AnyHttpUrl | None:
        if value is not None:
            parts = urlsplit(str(value))
            if parts.username is not None or parts.password is not None or parts.query or parts.fragment:
                raise ValueError("Base URL 不能包含用户名、密码、查询参数或片段")
            host = (parts.hostname or "").strip().lower().rstrip(".")
            if not host:
                raise ValueError("Base URL 缺少有效主机名")
            try:
                ip = ipaddress.ip_address(host)
            except ValueError:
                ip = None
            if ip is not None:
                if ip.is_link_local or ip.is_multicast or ip.is_unspecified or ip.is_reserved:
                    raise ValueError("Base URL 不允许指向保留或链路本地地址")
                if not settings.app.debug and (ip.is_private or ip.is_loopback):
                    raise ValueError("生产环境 Base URL 不允许指向回环或内网地址")
            elif not settings.app.debug and (
                host == "localhost" or host.endswith(".localhost") or host.endswith(".local") or host.endswith(".internal")
            ):
                raise ValueError("生产环境 Base URL 不允许指向本地或内网域名")
        return value

    @model_validator(mode="after")
    def normalize_provider_base_url(self) -> "PlatformParameters":
        """百炼平台自动将裸域名或原生 /api/v1 归一化为 OpenAI 兼容端点 /compatible-mode/v1。"""
        if self.provider == "dashscope" and self.base_url is not None:
            parts = urlsplit(str(self.base_url))
            cleaned_path = parts.path.rstrip("/")
            if cleaned_path in ("", "/api/v1"):
                self.base_url = AnyHttpUrl(f"{parts.scheme}://{parts.netloc}/compatible-mode/v1")
        return self


class PlatformCreate(PlatformParameters):
    # 省略保留现有密钥。null 明确清除。密钥不会进入读响应。
    api_key: SecretStr | None = Field(default=None, max_length=4096)


class PlatformUpdate(PlatformCreate):
    id: UUID


class PlatformKey(BaseModel):
    id: UUID


class PlatformQuotaQuery(PlatformKey):
    """查询百炼平台限流与定价请求，支持 force_refresh 绕过 Redis 缓存。"""

    force_refresh: bool = False


class PlatformDelete(PlatformKey):
    model_ids: list[ModelId] = Field(default_factory=list)
    force: bool = False


class IngestionReference(BaseModel):
    file_name: str
    knowledge_base: str
    status: str


class CatalogReferences(BaseModel):
    dependency: Literal["catalog_references"] = "catalog_references"
    roles: list[str]
    knowledge_bases: list[str]
    ingestion_jobs: list[IngestionReference]


class PlatformView(PlatformParameters):
    id: UUID
    has_api_key: bool
    api_key: str | None = None


class ModelSaveResponse(BaseModel):
    ok: bool = True
    reindex_documents: int = 0


class ClearLocalVoiceProfilesResponse(OkResponse):
    removed_voice_profiles: int


class ImportBailianResponse(OkResponse):
    added_models: int


class BailianPriceView(BaseModel):
    type: str
    price: str
    price_unit: str
    price_name: str
    range_name: str


class BailianModelQuotaView(BaseModel):
    model: str
    name: str
    context_window: int | None = None
    max_input_tokens: int | None = None
    max_output_tokens: int | None = None
    request_limit: int | None = None
    request_limit_period: int | None = None
    usage_limit: int | None = None
    usage_limit_field: str | None = None
    usage_limit_period: int | None = None
    workspace_request_limit: int | None = None
    workspace_usage_limit: int | None = None
    prices: list[BailianPriceView] = Field(default_factory=list)


class BailianPlatformQuotasResponse(OkResponse):
    platform_id: UUID
    models: list[BailianModelQuotaView]


class ProviderView(BaseModel):
    name: ProviderName
    label: str
    kinds: tuple[CatalogModelKind, ...]
    requires_api_key: bool
    default_base_url: str


class RoleView(BaseModel):
    role: CatalogRole
    label: str
    kind: ModelKind
    group: ModelRoleGroup
    model_id: str


class ConsoleResponse(BaseModel):
    can_manage: bool
    models: list[ModelView]
    platforms: list[PlatformView]
    providers: list[ProviderView]
    roles: list[RoleView]


class ModelMetaResponse(BaseModel):
    loaded_models: list[str]
    roles: dict[str, str]
    role_options: list[ModelRoleOptions]
    model_labels: dict[str, str]
