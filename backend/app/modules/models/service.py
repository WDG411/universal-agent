# PostgreSQL 是目录的事实来源。控制台修改提交后更新运行时；其他 API 进程由 LISTEN/NOTIFY 同步。

import asyncio  # 使用 Python 异步任务与事件循环。
from collections.abc import Collection, Iterable, Mapping
from dataclasses import asdict, dataclass, field, replace
from urllib.parse import urlsplit
from sqlalchemy import select
from uuid import UUID, uuid4  # 使用贯穿 API、数据库和检查点的标准标识类型，并生成独立的随机标识。
from typing import Any  # 引入 Any，供下文使用。

from psycopg import AsyncConnection  # 引入 AsyncConnection，供下文使用。
from sqlalchemy.exc import IntegrityError  # 引入 IntegrityError，供下文使用。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.core.config import load_merged_env, settings  # 引入供本文件共用的 load_merged_env、settings。
from app.core.exceptions import ApplicationError, ConflictError, ForbiddenError  # 引入供本文件共用的 ApplicationError、ConflictError、ForbiddenError。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.database import open_session  # 打开独立的短生命周期会话。
from app.infra.llm import ModelFactory, ModelNotFoundError, ModelRegistry, ProviderSpec, model_registry
from app.infra.llm.providers import PROVIDERS  # 引入 PROVIDERS，供下文使用。
from app.infra.llm.roles import ROLE_SPECS, CatalogRole, list_model_role_options
from app.infra.redis import (
    BAILIAN_QUOTAS_CACHE_TTL_SECONDS,
    bailian_quotas_key,
    cache_delete,
    cache_get_json,
    cache_set_json,
)
from app.infra.speech import SUPPORTED_ASR_MODELS, SUPPORTED_TTS_MODELS
from app.modules.auth.models import User  # 引入 User，供下文使用。
from app.modules.voice.references import clear_local_voice_profiles, voice_profile_models

from .bailian_catalog import BAILIAN_MODEL_PRESETS, SPEECH_PRESETS
from .bailian_client import BailianCatalogClient, discover_bailian_presets
from .credentials import decrypt_key, encrypt_key  # 引入供本文件共用的 decrypt_key、encrypt_key。
from .models import CatalogRevision, ModelEntry, ModelPlatform, RoleBinding  # 引入供本文件共用的 CatalogRevision、ModelEntry、ModelPlatform、RoleBinding。
from .repository import CHANGE_CHANNEL, ModelCatalogRepository  # 引入供本文件共用的 CHANGE_CHANNEL、ModelCatalogRepository。
from .schemas import (  # 从 .schemas 引入下面这组依赖。
    BailianModelQuotaView, BailianPlatformQuotasResponse, BailianPriceView, CatalogModelKind, ClearLocalVoiceProfilesResponse, ConsoleResponse, ImportBailianResponse, ModelCreate, ModelKey,
    ModelMetaResponse, ModelSaveResponse, ModelUpdate, ModelView,
    PlatformCreate, PlatformDelete, PlatformKey, PlatformQuotaQuery, PlatformUpdate, PlatformView, ProviderView, RoleUpdate, RoleView,
    SpeechModelKind,
    CatalogReferences, IngestionReference,
)  # 结束本组导入项。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
_KIND_SECTION = {"chat": "models", "embedding": "embeddings", "rerank": "rerankers"}  # 设置_KIND_SECTION。
_SPEECH_UPSTREAMS: dict[str, frozenset[str]] = {
    "asr": SUPPORTED_ASR_MODELS,
    "tts": SUPPORTED_TTS_MODELS,
}


@dataclass(frozen=True, slots=True)
class SpeechModelOption:
    id: str
    display_name: str
    upstream_name: str


@dataclass(frozen=True, slots=True)
class SpeechModelConnection(SpeechModelOption):
    platform_id: UUID
    base_url: str
    api_key: str = field(repr=False)


def _new_entry(user_id: int, payload: ModelCreate) -> ModelEntry:
    return ModelEntry(id=str(uuid4()), user_id=user_id, **payload.model_dump())

def _default_base_url(provider: str, env: Mapping[str, str]) -> str:  # 声明 _default_base_url 入口，具体输入和返回值由签名约束。
    spec = PROVIDERS[provider].spec  # 设置spec。
    return env.get(spec.base_url_env, "").strip() or spec.default_base_url  # 返回清理边缘的字符或spec的 default_base_url。


def _available(platform: ModelPlatform) -> bool:
    return bool(platform.api_key_ciphertext or not PROVIDERS[platform.provider].spec.api_key_env)

def _check_public_endpoint(provider: str, url: str) -> None:
    """Custom gateways can access internal services. Ordinary users use provider-owned endpoints."""
    spec = PROVIDERS[provider].spec
    if url == spec.default_base_url:
        return
    parts = urlsplit(url)
    host = parts.hostname or ""
    official_workspace = provider == "dashscope" and parts.scheme == "https" and parts.port in (None, 443) and (
        host == "dashscope-intl.aliyuncs.com" or host.endswith((".cn-beijing.maas.aliyuncs.com", ".ap-southeast-1.maas.aliyuncs.com"))
    )
    if not official_workspace:
        raise ForbiddenError("此平台地址需要管理员配置，可使用提供商默认地址")

def _provider_kinds(provider: str) -> tuple[CatalogModelKind, ...]:
    kinds = PROVIDERS[provider].kinds
    if provider == "dashscope":
        return (*kinds, "asr", "tts")
    return kinds


def _connection_spec(platform: ModelPlatform) -> ProviderSpec:
    spec = replace(PROVIDERS[platform.provider].spec, api_key_env="")
    if platform.base_url is not None:
        spec = replace(spec, base_url=platform.base_url)
    if platform.api_key_ciphertext:
        spec = replace(spec, api_key=decrypt_key(platform.api_key_ciphertext))
    return spec


def _build_registry(  # 声明 _build_registry 入口，具体输入和返回值由签名约束。
    models: list[ModelEntry], roles: list[RoleBinding], platforms: list[ModelPlatform], *, eager: bool = False,  # 传入启动时是否预建客户端。
) -> ModelRegistry:  # 使用ModelRegistry作为当前表达式的输入。
    # 每个平台只解析一次连接并解密一次。模型仍独立保存上游名称和模态参数。
    env = load_merged_env()  # load_merged_env 的结果，结果存入env。
    raw: dict[str, Any] = {  # 设置raw并声明其类型。
        "providers": {}, "models": {}, "embeddings": {}, "rerankers": {},  # 将providers加入当前映射。
        # 只装配当前应用声明的职责。
        "roles": {role.role: role.model_id for role in roles if role.role in ROLE_SPECS},  # 将roles加入当前映射。
    }  # 结束当前键值映射。
    for platform in platforms:  # 逐项处理platforms中的 platform。
        if not _available(platform):  # 仅当条件成立时执行：未满足_available 的结果。
            continue  # 结束当前项的处理并检查下一项。
        raw["providers"][str(platform.id)] = asdict(_connection_spec(platform))

    for entry in models:  # 逐项处理models中的 entry。
        platform_id = str(entry.platform_id)  # 转换为字符串，结果存入platform_id。
        section = _KIND_SECTION.get(entry.kind)
        if section is None or not entry.enabled or platform_id not in raw["providers"]:
            continue  # 结束当前项的处理并检查下一项。
        raw[section][entry.id] = {
            "provider": platform_id,  # 将上游适配器标识加入当前映射。
            "upstream_name": entry.upstream_name,  # 将upstream_name加入当前映射。
            "temperature": entry.temperature,  # 将模型采样温度加入当前映射。
            "max_tokens": entry.max_tokens,  # 将生成长度的 Token 上限加入当前映射。
            "dimensions": entry.dimensions,  # 将向量维数加入当前映射。
            "index_key": str(entry.catalog_id),  # 将向量索引代际键加入当前映射。
            "disable_thinking": entry.disable_thinking,  # 将是否关闭上游思考模式加入当前映射。
        }  # 结束当前键值映射。
    # 一次发布完整目录，监听进程和请求不会看到部分更新。
    return ModelRegistry(env=env).load_config(raw, eager=eager)  # 返回load_config 的结果。


async def refresh_model_catalog(user_id: int | None = None, *, eager: bool = False) -> None:
    if user_id is None:
        # 仅刷新当前进程已缓存的账号，避免全表扫描与冷用户预加载。
        for owner in model_registry.cached_user_ids():
            await refresh_model_catalog(owner, eager=eager)
        await model_registry.drain_retired()
        return

    async with open_session() as session:
        repo = ModelCatalogRepository(session)
        version = (await repo.revision(user_id)).version
        if version <= model_registry.version(user_id):
            return
        replacement = _build_registry(
            await repo.models(user_id), await repo.roles(user_id), await repo.platforms(user_id), eager=eager,
        )
    model_registry.install(user_id, version, replacement)
    await model_registry.drain_retired()


async def get_user_catalog(user_id: int) -> ModelRegistry:
    await refresh_model_catalog(user_id)
    return model_registry.for_user(user_id)


async def listen_for_model_changes() -> None:  # 订阅模型目录刷新通知。
    # 先 LISTEN 再同步一次，覆盖建立监听或重连期间已提交的更新。
    while True:  # 继续迭代，直到条件变化：真。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            async with await AsyncConnection.connect(  # 在受控上下文中等待connect 的结果，退出时自动清理。
                settings.db.checkpoint_url, autocommit=True, connect_timeout=5,  # 为调用传入 autocommit。
            ) as connection:  # 使用数据库连接作为当前表达式的输入。
                # 通知通道名是模块常量，通知无需携带模型配置或模型名称。
                await connection.execute(f"LISTEN {CHANGE_CHANNEL}")  # 等待execute 的结果完成。
                await refresh_model_catalog()  # 等待按数据库版本刷新进程内模型目录完成。
                # 将通知视作失效信号。真实目录数据始终从业务表重新读取。
                async for notification in connection.notifies():
                    if notification.payload.isdecimal():
                        owner = int(notification.payload)
                        if model_registry.is_cached(owner):
                            await refresh_model_catalog(owner)
        except Exception:  # 捕获Exception并进入恢复或响应处理。
            logger.exception("模型目录监听中断")  # 记录异常及调用栈。
        # 连接异常时退避，防止 PostgreSQL 未就绪期间密集重连。
        await asyncio.sleep(2)  # 等待让出事件循环并等待完成。


class ModelCatalogService:  # 协调模型目录权限、持久写入和运行时刷新。
    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.session = session  # 设置self.session。
        self.repo = ModelCatalogRepository(session)  # 创建 ModelCatalogRepository 实例，结果存入self.repo。

    async def lock_for_speech(self, user_id: int) -> None:
        """Hold a shared catalog lock until the caller's short transaction closes."""
        await self.repo.revision(user_id)

    async def list_speech_models(self, user_id: int, kind: SpeechModelKind) -> list[SpeechModelOption]:
        """List enabled, configured speech models without exposing credentials."""
        return [
            SpeechModelOption(model.id, model.display_name, model.upstream_name)
            for model, platform in await self.repo.speech_models(user_id, kind, _SPEECH_UPSTREAMS[kind])
            if _available(platform)
        ]

    async def resolve_speech_model(
        self,
        user_id: int,
        model_id: str,
        kind: SpeechModelKind,
        *,
        require_enabled: bool = True,
        lock_catalog: bool = False,
    ) -> SpeechModelConnection:
        """Resolve current provider credentials for an authorized speech use case.

        Profile creation may hold a shared catalog lock until its transaction commits.
        Cleanup of an existing profile may resolve its disabled model.
        """
        if lock_catalog:
            await self.lock_for_speech(user_id)
        rows = await self.repo.speech_models(
            user_id, kind, _SPEECH_UPSTREAMS[kind], model_id=model_id, require_enabled=require_enabled,
        )
        if not rows:
            raise ApplicationError("请选择可用且类型匹配的语音模型", status_code=422, code="INVALID_SPEECH_MODEL")
        model, platform = rows[0]
        env = load_merged_env()
        if not _available(platform):
            raise ApplicationError("语音模型平台缺少可用的凭证", status_code=503, code="SPEECH_MODEL_UNAVAILABLE")
        api_key, base_url = ModelFactory.resolve_auth(_connection_spec(platform), env)
        return SpeechModelConnection(model.id, model.display_name, model.upstream_name, platform.id, base_url, api_key)

    async def get_metadata(self, user_id: int) -> ModelMetaResponse:
        catalog = await get_user_catalog(user_id)
        return ModelMetaResponse(
            loaded_models=catalog.list_models(),
            roles=catalog.list_roles(),
            role_options=list_model_role_options(catalog),
            model_labels={entry.id: entry.display_name for entry in await self.repo.models(user_id)},
        )

    async def get_console(self, user: User) -> ConsoleResponse:
        await self.repo.revision(user.id)  # 等待revision 的结果完成。
        env = load_merged_env()  # load_merged_env 的结果，结果存入env。
        platforms = await self.repo.platforms(user.id)
        bindings = {row.role: row.model_id for row in await self.repo.roles(user.id)}  # 设置bindings。
        return ConsoleResponse(  # 返回创建 ConsoleResponse 实例。
            # 这个标记只影响前端显示。服务端每个写入口都单独校验权限。
            can_manage=True,
            models=[  # 为调用传入 models。
                ModelView(  # 为返回值组装当前分项。
                    id=model.id, display_name=model.display_name, upstream_name=model.upstream_name,  # 为调用传入 id。
                    platform_id=model.platform_id, kind=model.kind,  # 提供类型标识。
                    enabled=model.enabled, temperature=model.temperature, max_tokens=model.max_tokens,  # 提供是否启用。
                    disable_thinking=model.disable_thinking, dimensions=model.dimensions,  # 提供向量维数。
                )  # 结束 ModelView 的参数列表。
                for model in await self.repo.models(user.id)  # 持续消费当前序列的元素。
            ],  # 结束 ConsoleResponse 的参数列表。
            platforms=[  # 为调用传入 platforms。
                PlatformView(  # 为返回值组装当前分项。
                    id=platform.id, name=platform.name, provider=platform.provider,  # 为调用传入 id。
                    base_url=platform.base_url,  # 提供上游请求地址。
                    has_api_key=bool(platform.api_key_ciphertext),
                    api_key=decrypt_key(platform.api_key_ciphertext) if platform.api_key_ciphertext else None,
                )  # 结束 PlatformView 的参数列表。
                for platform in platforms
            ],  # 结束 ConsoleResponse 的参数列表。
            providers=[  # 为调用传入 providers。
                ProviderView(  # 为返回值组装当前分项。
                    name=name, label=adapter.label, kinds=_provider_kinds(name),
                    requires_api_key=bool(adapter.spec.api_key_env),
                    default_base_url=_default_base_url(name, env),  # 为调用传入 default_base_url。
                )  # 结束 ProviderView 的参数列表。
                # 提供商能力由后端返回，前端复用这份列表可避免添加无法处理的模型类型。
                for name, adapter in PROVIDERS.items()  # 持续消费当前序列的元素。
            ],  # 结束 ConsoleResponse 的参数列表。
            roles=[  # 为调用传入 roles。
                # 职责返回顺序与会话配置一致，绑定值取自数据库。
                RoleView(role=role, label=spec.label, kind=spec.kind, group=spec.group, model_id=bindings.get(role, ""))  # 提供模型职责。
                for role, spec in ROLE_SPECS.items()  # 持续消费当前序列的元素。
            ],  # 结束 ConsoleResponse 的参数列表。
        )  # 结束 ConsoleResponse 的参数列表。

    async def _start_edit(self, user: User) -> CatalogRevision:  # 声明异步 _start_edit 入口，具体输入和返回值由签名约束。
        return await self.repo.revision(user.id, writable=True)

    async def _finish_edit(self, revision: CatalogRevision) -> None:  # 声明异步 _finish_edit 入口，具体输入和返回值由签名约束。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            # 查询新的快照前刷新写入，以便同时校验约束和解析将要生效的数据。
            await self.session.flush()  # 等待发送挂起的数据库变更以触发约束校验完成。
            # _build_registry 的结果，结果存入replacement。
            owner = revision.user_id
            replacement = _build_registry(await self.repo.models(owner), await self.repo.roles(owner), await self.repo.platforms(owner))
            # 增加版本并登记 PostgreSQL 通知。数据库提交时才会把信号交给监听方。
            version = await self.repo.notify_change(revision)  # 等待notify_change 的结果，结果存入version。
            await self.session.commit()  # 等待提交事务并持久化操作完成。
        # 服务层预检查负责可读提示；并发产生的新外键引用由数据库再兜底。
        except IntegrityError as exc:  # 捕获IntegrityError并进入恢复或响应处理。
            await self.session.rollback()  # 等待回滚当前事务完成。
            constraint = getattr(getattr(exc.orig, "__cause__", None), "constraint_name", None)
            if constraint == "models_owner_platform_upstream_key":
                raise ConflictError("该平台已有同名上游模型", code="MODEL_ALREADY_EXISTS") from exc
            raise ConflictError("模型仍被引用，无法完成修改", code="MODEL_IN_USE") from exc
        # 先提交再替换。运行中的 SDK 引用在当前调用结束前仍可用。
        model_registry.install(owner, version, replacement)  # 调用 install 处理当前值。

    async def _get(self, user_id: int, model_id: str) -> ModelEntry:  # 声明异步 _get 入口，具体输入和返回值由签名约束。
        # 按稳定主键读取可编辑的 ORM 对象，状态或名称变更不会改变被引用的 ID。
        model = await self.session.get(ModelEntry, model_id)  # 等待查找指定键并允许按默认值处理缺失，结果存入模型客户端。
        if model is None or model.user_id != user_id:
            raise ModelNotFoundError("模型目录中找不到该条目")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。
        return model  # 返回模型客户端。

    async def _get_platform(self, user_id: int, platform_id: UUID) -> ModelPlatform:  # 声明异步 _get_platform 入口，具体输入和返回值由签名约束。
        platform = await self.session.get(ModelPlatform, platform_id)  # 等待查找指定键并允许按默认值处理缺失，结果存入platform。
        if platform is None or platform.user_id != user_id:
            raise ApplicationError("指定平台不存在", status_code=404, code="MODEL_PLATFORM_NOT_FOUND")  # 抛出创建 ApplicationError 实例，交由上层处理。
        return platform  # 返回platform。

    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _check_kind(provider: str, kind: str) -> None:  # 声明 _check_kind 入口，具体输入和返回值由签名约束。
        if kind not in _provider_kinds(provider):
            raise ApplicationError("所选平台的提供商不支持此模型类型", status_code=422, code="INVALID_MODEL_PROVIDER")  # 抛出创建 ApplicationError 实例，交由上层处理。

    @staticmethod
    def _check_speech_upstream(kind: str, upstream_name: str) -> None:
        supported = _SPEECH_UPSTREAMS.get(kind)
        if supported is not None and upstream_name not in supported:
            raise ApplicationError(
                f"语音模型可选上游名称：{'、'.join(sorted(supported))}",
                status_code=422,
                code="UNSUPPORTED_SPEECH_UPSTREAM",
            )

    async def _check_voice_references(self, user_id: int, model_ids: Iterable[str]) -> None:
        referenced = await voice_profile_models(self.session, user_id, model_ids)
        if referenced:
            raise ConflictError(
                "模型仍被复刻音色引用，请先处理本地音色记录",
                code="MODEL_IN_USE", detail={"dependency": "voice_profiles", "model_ids": referenced},
            )

    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _apply_platform(user: User, platform: ModelPlatform, payload: PlatformCreate) -> None:
        target_url = str(payload.base_url).rstrip("/") if payload.base_url is not None else None  # 按当前条件为target_url选择对应值。
        # 仅当条件成立时执行：platform的 api_key_ciphertext且「api_key」不在结构化载荷的 model_fields_set且上游适配器标识…。
        if platform.api_key_ciphertext and "api_key" not in payload.model_fields_set and (
            platform.provider != payload.provider or platform.base_url != target_url  # 使用结构化载荷作为当前表达式的输入。
        ):  # 结束参数声明，进入函数体。
            # 地址或协议变化后，由管理员显式确认新平台使用哪一份密钥。
            raise ApplicationError(  # 抛出创建 ApplicationError 实例，交由上层处理。
                "更换提供商或 Base URL 时，请重新填写或清除平台 API Key",  # 提供当前调用所需的文本或标识。
                status_code=422, code="MODEL_KEY_REENTRY_REQUIRED",  # 提供HTTP 状态码。
            )  # 结束 ApplicationError 的参数列表。
        platform.name = payload.name  # 设置platform.name。
        platform.provider = payload.provider  # 设置platform.provider。
        platform.base_url = target_url  # 设置platform.base_url。
        if "api_key" in payload.model_fields_set:  # 仅当条件成立时执行：「api_key」属于结构化载荷的 model_fields_set。
            value = payload.api_key.get_secret_value().strip() if payload.api_key is not None else ""  # 按当前条件为value选择对应值。
            platform.api_key_ciphertext = encrypt_key(value) if value else None  # 按当前条件为platform.api_key_ciphertext选择对应值。
        if not _available(platform):
            raise ApplicationError(  # 抛出创建 ApplicationError 实例，交由上层处理。
                "请填写此平台的 API Key", status_code=422, code="MODEL_API_KEY_REQUIRED",  # 提供HTTP 状态码。
            )  # 结束 ApplicationError 的参数列表。

    async def _reindex(self, models: list[ModelEntry]) -> int:  # 声明异步 _reindex 入口，具体输入和返回值由签名约束。
        if not models:  # 仅当条件成立时执行：未满足models。
            return 0  # 返回0。
        # 模型行的提交顺序与 Worker 一致。新代际映射至独立 Milvus 集合。
        count = 0  # 设置count。
        for model in models:  # 逐项处理models中的 模型客户端。
            model.catalog_id = uuid4()  # 派生新索引代际。
            await self.session.flush()  # 在更新文档前先锁住模型行。
            count += await self.repo.queue_reindex(model.id, model.catalog_id)  # 为已就绪文档创建新代际任务。
        return count  # 返回count。

    async def _check_unused(self, model_ids: Collection[str], user_id: int) -> None:
        roles = await self.repo.referenced_roles(model_ids, user_id)
        bases = await self.repo.referenced_knowledge_bases(model_ids, user_id)
        jobs = await self.repo.referenced_ingestion_jobs(model_ids, user_id)
        if not (roles or bases or jobs):
            return
        visible_jobs = [
            IngestionReference(file_name=file_name, knowledge_base=base_name, status=status)
            for file_name, base_name, status in jobs
        ]
        detail = CatalogReferences(
            roles=[ROLE_SPECS[role].label if role in ROLE_SPECS else role for role in roles],
            knowledge_bases=bases,
            ingestion_jobs=visible_jobs,
        )
        raise ConflictError("存在模型引用，请先处理以下条目", code="MODEL_IN_USE", detail=detail.model_dump())

    async def create_platform(self, user: User, payload: PlatformCreate) -> None:  # 声明异步 create_platform 入口，具体输入和返回值由签名约束。
        revision = await self._start_edit(user)  # 等待_start_edit 的结果，结果存入revision。
        platform = ModelPlatform(user_id=user.id)  # 创建 ModelPlatform 实例，结果存入platform。
        self._apply_platform(user, platform, payload)  # 调用 _apply_platform 处理当前值。
        self.session.add(platform)  # 把当前对象纳入会话或集合。
        await self._finish_edit(revision)  # 等待_finish_edit 的结果完成。

    async def update_platform(self, user: User, payload: PlatformUpdate) -> ModelSaveResponse:  # 声明异步 update_platform 入口，具体输入和返回值由签名约束。
        revision = await self._start_edit(user)  # 等待_start_edit 的结果，结果存入revision。
        platform = await self._get_platform(user.id, payload.id)  # 等待_get_platform 的结果，结果存入platform。
        attached = await self.repo.platform_models(platform.id, user.id)
        for entry in attached:  # 逐项处理attached中的 entry。
            self._check_kind(payload.provider, entry.kind)  # 调用 _check_kind 处理当前值。

        previous_connection = platform.provider, platform.base_url  # 设置previous_connection。
        self._apply_platform(user, platform, payload)  # 调用 _apply_platform 处理当前值。
        reindex_count = 0  # 设置reindex_count。
        if (platform.provider, platform.base_url) != previous_connection:  # 仅当条件成立时执行：有序元组不同于previous_connection。
            await self._check_voice_references(user.id, (entry.id for entry in attached if entry.kind == "tts"))
            reindex_count = await self._reindex([entry for entry in attached if entry.kind == "embedding"])  # 等待_reindex 的结果，结果存入reindex_count。

        await self._finish_edit(revision)  # 等待_finish_edit 的结果完成。
        await cache_delete(bailian_quotas_key(platform.id))
        return ModelSaveResponse(reindex_documents=reindex_count)  # 返回创建 ModelSaveResponse 实例。

    async def delete_platform(self, user: User, payload: PlatformDelete) -> None:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.id)
        platform_id = platform.id
        attached = await self.repo.platform_models(platform_id, user.id)
        model_ids = {model.id for model in attached}
        # Compare under the catalog lock so concurrent edits cannot add unconfirmed models.
        if model_ids != set(payload.model_ids):
            raise ConflictError("关联模型列表已变化，请核对后重新确认", code="MODEL_PLATFORM_MODELS_CHANGED")
        if model_ids:
            await self._check_unused(model_ids, user.id)
            await self._check_voice_references(user.id, (model.id for model in attached if model.kind == "tts"))
            try:
                # Delete the children first while keeping the whole change in one transaction.
                await self.repo.delete_platform_models(platform_id, user.id, model_ids)
            except IntegrityError as exc:
                await self.session.rollback()
                raise ConflictError("模型仍被引用，无法完成删除", code="MODEL_IN_USE") from exc
        await self.session.delete(platform)
        await self._finish_edit(revision)
        await cache_delete(bailian_quotas_key(platform_id))

    async def create(self, user: User, payload: ModelCreate) -> None:  # 声明异步 create 入口，具体输入和返回值由签名约束。
        revision = await self._start_edit(user)  # 等待_start_edit 的结果，结果存入revision。
        platform = await self._get_platform(user.id, payload.platform_id)  # 等待_get_platform 的结果，结果存入platform。
        self._check_kind(platform.provider, payload.kind)  # 调用 _check_kind 处理当前值。
        self._check_speech_upstream(payload.kind, payload.upstream_name)
        self.session.add(_new_entry(user.id, payload))
        await self._finish_edit(revision)  # 等待_finish_edit 的结果完成。
        await cache_delete(bailian_quotas_key(platform.id))

    async def import_bailian(
        self, user: User, payload: PlatformKey, *, speech_only: bool = False,
    ) -> ImportBailianResponse:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.id)
        if platform.provider != "dashscope":
            raise ApplicationError("请选择 DashScope 平台", status_code=422, code="INVALID_MODEL_PROVIDER")
        # Match the database uniqueness key and keep every existing model configuration.
        existing = await self.repo.platform_model_names(platform.id)
        if platform.api_key_ciphertext:
            env = load_merged_env()
            client = BailianCatalogClient(
                base_url=platform.base_url or _default_base_url("dashscope", env),
                api_key=decrypt_key(platform.api_key_ciphertext),
            )
            remote_models, authorized_ids, compatible_ids = await asyncio.gather(
                client.fetch_models(),
                client.fetch_authorized_model_ids(),
                client.fetch_compatible_model_ids(),
            )
            candidates = discover_bailian_presets(
                remote_models,
                authorized_ids,
                compatible_chat_ids=compatible_ids,
                speech_only=speech_only,
            )
        else:
            presets = SPEECH_PRESETS if speech_only else BAILIAN_MODEL_PRESETS
            candidates = [(preset, preset.upstream_name) for preset in presets]

        entries = [
            _new_entry(user.id, ModelCreate(
                platform_id=platform.id,
                kind=preset.kind,
                upstream_name=preset.upstream_name,
                display_name=preset.upstream_name,
                dimensions=preset.dimensions,
            ))
            for preset, display_name in candidates
            if preset.upstream_name not in existing
        ]
        if entries:
            self.session.add_all(entries)
            await self._finish_edit(revision)
            await cache_delete(bailian_quotas_key(platform.id))
        return ImportBailianResponse(added_models=len(entries))

    async def get_bailian_quotas(
        self, user: User, payload: PlatformKey | PlatformQuotaQuery,
    ) -> BailianPlatformQuotasResponse:
        platform = await self._get_platform(user.id, payload.id)
        if platform.provider != "dashscope":
            raise ApplicationError("仅 DashScope 平台支持查询限流与定价信息", status_code=422, code="INVALID_MODEL_PROVIDER")
        if not platform.api_key_ciphertext:
            raise ApplicationError("请先为该百炼平台配置 API Key", status_code=422, code="MODEL_KEY_REQUIRED")

        cache_k = bailian_quotas_key(platform.id)
        force_refresh = bool(getattr(payload, "force_refresh", False))
        if not force_refresh:
            cached = await cache_get_json(cache_k)
            if isinstance(cached, dict):
                try:
                    return BailianPlatformQuotasResponse.model_validate(cached)
                except Exception:
                    pass

        env = load_merged_env()
        client = BailianCatalogClient(
            base_url=platform.base_url or _default_base_url("dashscope", env),
            api_key=decrypt_key(platform.api_key_ciphertext),
        )
        saved_names = await self.repo.platform_model_names(platform.id)
        remote_models, limits = await asyncio.gather(client.fetch_models(), client.fetch_limits())
        by_id = {m.model: m for m in remote_models}
        target_ids = sorted(saved_names) if saved_names else sorted(by_id.keys())
        items: list[BailianModelQuotaView] = []
        for model_id in target_ids:
            remote = by_id.get(model_id)
            limit = limits.get(model_id)
            if remote is None and limit is None:
                continue
            items.append(BailianModelQuotaView(
                model=model_id,
                name=remote.name if remote else model_id,
                context_window=remote.context_window if remote else None,
                max_input_tokens=remote.max_input_tokens if remote else None,
                max_output_tokens=remote.max_output_tokens if remote else None,
                request_limit=limit.request_limit if limit else None,
                request_limit_period=limit.request_limit_period if limit else None,
                usage_limit=limit.usage_limit if limit else None,
                usage_limit_field=limit.usage_limit_field if limit else None,
                usage_limit_period=limit.usage_limit_period if limit else None,
                workspace_request_limit=limit.workspace_request_limit if limit else None,
                workspace_usage_limit=limit.workspace_usage_limit if limit else None,
                prices=[
                    BailianPriceView(
                        type=price.type,
                        price=price.price,
                        price_unit=price.price_unit,
                        price_name=price.price_name,
                        range_name=price.range_name,
                    )
                    for price in (remote.prices if remote else ())
                ],
            ))
        response = BailianPlatformQuotasResponse(platform_id=platform.id, models=items)
        await cache_set_json(
            cache_k,
            response.model_dump(mode="json"),
            ttl_seconds=BAILIAN_QUOTAS_CACHE_TTL_SECONDS,
        )
        return response

    async def update(self, user: User, payload: ModelUpdate) -> ModelSaveResponse:  # 声明异步 update 入口，具体输入和返回值由签名约束。
        revision = await self._start_edit(user)  # 等待_start_edit 的结果，结果存入revision。
        model = await self._get(user.id, payload.id)  # 等待_get 的结果，结果存入模型客户端。
        platform = await self._get_platform(user.id, payload.platform_id)  # 等待_get_platform 的结果，结果存入platform。
        self._check_kind(platform.provider, payload.kind)  # 调用 _check_kind 处理当前值。
        self._check_speech_upstream(payload.kind, payload.upstream_name)
        if model.kind == "tts" and (model.kind, model.upstream_name, model.platform_id) != (
            payload.kind, payload.upstream_name, payload.platform_id,
        ):
            await self._check_voice_references(user.id, (model.id,))
        if payload.kind != model.kind or (not payload.enabled and model.enabled):  # 仅当条件成立时执行：类型标识不同于类型标识或未满足是否启用且是否启用。
            # 已挂载的索引和默认职责需要继续使用兼容、已启用的模型。
            await self._check_unused((model.id,), user.id)

        old_platform_id = model.platform_id
        old_space = (model.upstream_name, model.platform_id, model.dimensions)  # 设置old_space。
        for field, value in payload.model_dump(exclude={"id"}).items():  # 逐项处理items 的结果中的 有序元组。
            setattr(model, field, value)  # 调用 setattr 处理当前值。
        new_space = (model.upstream_name, model.platform_id, model.dimensions)  # 设置new_space。
        reindex_count = await self._reindex([model]) if model.kind == "embedding" and old_space != new_space else 0  # 按当前条件为reindex_count选择对应值。

        await self._finish_edit(revision)  # 等待_finish_edit 的结果完成。
        await cache_delete(bailian_quotas_key(old_platform_id), bailian_quotas_key(platform.id))
        return ModelSaveResponse(reindex_documents=reindex_count)  # 返回创建 ModelSaveResponse 实例。

    async def delete(self, user: User, payload: ModelKey) -> None:  # 按指定条件移除记录。
        revision = await self._start_edit(user)  # 等待_start_edit 的结果，结果存入revision。
        model = await self._get(user.id, payload.id)  # 等待_get 的结果，结果存入模型客户端。
        platform_id = model.platform_id
        await self._check_unused((model.id,), user.id)
        if model.kind == "tts":
            await self._check_voice_references(user.id, (model.id,))
        # 仅删除目录记录。已引用项先被业务检查或 PostgreSQL 外键拒绝。
        await self.session.delete(model)  # 等待按指定条件移除记录完成。
        await self._finish_edit(revision)  # 等待_finish_edit 的结果完成。
        await cache_delete(bailian_quotas_key(platform_id))

    async def clear_local_voice_profiles(self, user: User, payload: ModelKey) -> ClearLocalVoiceProfilesResponse:
        await self._start_edit(user)
        model = await self._get(user.id, payload.id)
        if model.kind != "tts":
            raise ApplicationError("只能清理语音合成模型的音色引用", status_code=422, code="INVALID_SPEECH_MODEL")
        removed = await clear_local_voice_profiles(self.session, user.id, model.id)
        await self.session.commit()
        logger.info("用户清理模型的本地音色记录", user_id=user.id, model_id=payload.id, removed=removed)
        return ClearLocalVoiceProfilesResponse(removed_voice_profiles=removed)

    async def _require_role_model(self, user_id: int, role: CatalogRole, model_id: str) -> ModelEntry:
        model = await self._get(user_id, model_id)
        platform = await self._get_platform(user_id, model.platform_id)
        if model.kind != ROLE_SPECS[role].kind or not model.enabled or not _available(platform):
            raise ApplicationError("请为该职责选择可用且类型匹配的模型", status_code=422, code="INVALID_ROLE_MODEL")
        return model

    async def set_role(self, user: User, payload: RoleUpdate) -> None:  # 声明异步 set_role 入口，具体输入和返回值由签名约束。
        revision = await self._start_edit(user)  # 等待_start_edit 的结果，结果存入revision。
        binding = await self.session.get(RoleBinding, {"role": payload.role, "user_id": user.id})  # 等待查找指定键并允许按默认值处理缺失，结果存入binding。
        model = await self._require_role_model(user.id, payload.role, payload.model_id)
        # 更新默认绑定供后续请求使用。单轮覆盖仍按会话请求独立解析。
        if binding is None:
            self.session.add(RoleBinding(user_id=user.id, role=payload.role, kind=model.kind, model_id=model.id))
        else:
            binding.model_id = model.id
        await self._finish_edit(revision)  # 等待_finish_edit 的结果完成。
