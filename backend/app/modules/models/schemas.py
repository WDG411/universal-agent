# 控制台模型配置。连接密码只出现在写请求，从响应模型及校验错误中排除。

from typing import Annotated, Literal  # 引入供本文件共用的 Annotated、Literal。
from urllib.parse import urlsplit  # 引入 urlsplit，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

# 定义 Pydantic 数据对象，并声明模型字段的校验和默认值。
from pydantic import AnyHttpUrl, BaseModel, ConfigDict, Field, SecretStr, StringConstraints, field_validator, model_validator

from app.common.schemas import OkResponse

# 引入供本文件共用的 CatalogRole、ModelKind、ModelRoleGroup、ModelRoleOptions。
from app.infra.llm.roles import CatalogRole, ModelKind, ModelRoleGroup, ModelRoleOptions

ProviderName = Literal["ollama", "dashscope", "openai", "deepseek"]  # 设置ProviderName。
SpeechModelKind = Literal["asr", "tts"]
CatalogModelKind = ModelKind | SpeechModelKind
ModelId = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=180, pattern=r"^[\w./:-]+$")]  # 设置ModelId。
ModelName = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=180)]  # 设置ModelName。
DisplayName = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=120)]  # 设置DisplayName。


class ModelParameters(BaseModel):  # 定义 ModelParameters 的数据结构与行为。
    model_config = ConfigDict(extra="forbid")  # 创建 ConfigDict 实例，结果存入Pydantic 的模型行为配置。

    # 上游名用于实际请求，展示名是前端标签，两者都可编辑。
    display_name: DisplayName  # 声明界面显示名的类型约束。
    upstream_name: ModelName  # 声明upstream_name的类型约束。
    platform_id: UUID  # 声明platform_id的类型约束。
    kind: CatalogModelKind
    enabled: bool = True  # 设置是否启用并声明其类型。
    temperature: float | None = Field(default=None, ge=0, le=2)  # 为模型采样温度声明字段约束、默认值或环境别名。
    max_tokens: int | None = Field(default=None, gt=0, le=1_000_000)  # 为生成长度的 Token 上限声明字段约束、默认值或环境别名。
    disable_thinking: bool = False  # 设置是否关闭上游思考模式并声明其类型。
    dimensions: int | None = Field(default=None, gt=0, le=65536)  # 为向量维数声明字段约束、默认值或环境别名。

    @model_validator(mode="after")  # 为整个数据对象注册跨字段校验。
    def validate_parameters(self) -> "ModelParameters":  # 声明 validate_parameters 入口，具体输入和返回值由签名约束。
        if (self.kind == "embedding") != (self.dimensions is not None):  # 仅当条件成立时执行：类型标识等于「embedding」不同于向量维数不指向空值。
            raise ValueError("仅向量模型需要设置维度")  # 抛出创建 ValueError 实例，交由上层处理。
        # 仅当条件成立时执行：类型标识不同于「chat」且模型采样温度不指向空值或生成长度的 Token 上限不指向空值或是否关闭上游思考模式。
        if self.kind != "chat" and (self.temperature is not None or self.max_tokens is not None or self.disable_thinking):
            raise ValueError("仅对话模型允许设置生成参数")  # 抛出创建 ValueError 实例，交由上层处理。
        return self  # 返回当前实例。


class ModelCreate(ModelParameters):  # 定义 ModelCreate 的数据结构与行为。
    """创建模型时由服务端生成稳定内部 ID。"""


class ModelUpdate(ModelCreate):  # 定义 ModelUpdate 的数据结构与行为。
    id: ModelId  # 声明id的类型约束。


class ModelKey(BaseModel):  # 定义 ModelKey 的数据结构与行为。
    id: ModelId  # 声明id的类型约束。


class RoleUpdate(BaseModel):  # 定义 RoleUpdate 的数据结构与行为。
    role: CatalogRole  # 声明模型职责的类型约束。
    model_id: ModelId  # 声明内部模型 ID的类型约束。



class ModelView(ModelParameters):  # 定义 ModelView 的数据结构与行为。
    model_config = ConfigDict(from_attributes=True)  # 创建 ConfigDict 实例，结果存入Pydantic 的模型行为配置。
    id: ModelId  # 声明id的类型约束。


class PlatformParameters(BaseModel):  # 定义 PlatformParameters 的数据结构与行为。
    # 平台保存连接和凭证，模型共享该配置。
    model_config = ConfigDict(extra="forbid")  # 创建 ConfigDict 实例，结果存入Pydantic 的模型行为配置。

    name: DisplayName  # 声明name的类型约束。
    provider: ProviderName  # 声明上游适配器标识的类型约束。
    base_url: AnyHttpUrl | None = None  # 设置上游请求地址并声明其类型。

    @field_validator("base_url")  # 为字段注册输入验证。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    def validate_base_url(cls, value: AnyHttpUrl | None) -> AnyHttpUrl | None:  # 声明 validate_base_url 入口，具体输入和返回值由签名约束。
        if value is not None:  # 仅当条件成立时执行：value不指向空值。
            parts = urlsplit(str(value))  # urlsplit 的结果，结果存入parts。
            # 仅当条件成立时执行：parts的 username不指向空值或parts的 password不指向空值或检索查询或parts的 fragment。
            if parts.username is not None or parts.password is not None or parts.query or parts.fragment:
                raise ValueError("Base URL 不能包含用户名、密码、查询参数或片段")  # 抛出创建 ValueError 实例，交由上层处理。
        return value  # 返回value。


class PlatformCreate(PlatformParameters):  # 定义 PlatformCreate 的数据结构与行为。
    # 省略保留现有密钥。null 明确清除。密钥不会进入读响应。
    api_key: SecretStr | None = Field(default=None, max_length=4096)  # 为上游访问密钥声明字段约束、默认值或环境别名。


class PlatformUpdate(PlatformCreate):  # 定义 PlatformUpdate 的数据结构与行为。
    id: UUID  # 声明id的类型约束。


class PlatformKey(BaseModel):  # 定义 PlatformKey 的数据结构与行为。
    id: UUID  # 声明id的类型约束。


class PlatformQuotaQuery(PlatformKey):
    """查询百炼平台限流与定价请求，支持 force_refresh 绕过 Redis 缓存。"""

    force_refresh: bool = False


class PlatformDelete(PlatformKey):
    model_ids: list[ModelId] = Field(default_factory=list)


class IngestionReference(BaseModel):
    file_name: str
    knowledge_base: str
    status: str


class CatalogReferences(BaseModel):
    dependency: Literal["catalog_references"] = "catalog_references"
    roles: list[str]
    knowledge_bases: list[str]
    ingestion_jobs: list[IngestionReference]


class PlatformView(PlatformParameters):  # 定义 PlatformView 的数据结构与行为。
    id: UUID  # 声明id的类型约束。
    has_api_key: bool  # 声明has_api_key的类型约束。
    api_key: str | None = None  # 向当前账号所有者回显已保存的平台 API Key。


class ModelSaveResponse(BaseModel):  # 定义 ModelSaveResponse 的数据结构与行为。
    ok: bool = True  # 设置ok并声明其类型。
    reindex_documents: int = 0  # 设置本次排队重建索引的文档数并声明其类型。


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


class ProviderView(BaseModel):  # 定义 ProviderView 的数据结构与行为。
    name: ProviderName  # 声明name的类型约束。
    label: str  # 声明label的类型约束。
    kinds: tuple[CatalogModelKind, ...]
    requires_api_key: bool
    default_base_url: str  # 声明default_base_url的类型约束。


class RoleView(BaseModel):  # 定义 RoleView 的数据结构与行为。
    role: CatalogRole  # 声明模型职责的类型约束。
    label: str  # 声明label的类型约束。
    kind: ModelKind  # 声明类型标识的类型约束。
    # 设置页区分主图节点与知识库处理步骤。
    group: ModelRoleGroup  # 声明group的类型约束。
    model_id: str  # 声明内部模型 ID的类型约束。


class ConsoleResponse(BaseModel):  # 定义 ConsoleResponse 的数据结构与行为。
    can_manage: bool  # 声明can_manage的类型约束。
    models: list[ModelView]  # 声明models的类型约束。
    platforms: list[PlatformView]  # 声明platforms的类型约束。
    providers: list[ProviderView]  # 声明providers的类型约束。
    roles: list[RoleView]  # 声明roles的类型约束。


class ModelMetaResponse(BaseModel):  # 定义 ModelMetaResponse 的数据结构与行为。
    loaded_models: list[str]  # 声明loaded_models的类型约束。
    roles: dict[str, str]  # 声明roles的类型约束。
    role_options: list[ModelRoleOptions]  # 声明role_options的类型约束。
    # 内部 ID 仍用于提交和关联，界面统一取 display_name。
    model_labels: dict[str, str]  # 声明model_labels的类型约束。
