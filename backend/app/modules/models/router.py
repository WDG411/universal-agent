# 提供运行时职责目录与设置控制台。两者共享数据库版本，写入统一经过服务层授权。

from fastapi import APIRouter, Depends  # 按业务模块组织 FastAPI 路由，并让框架注入鉴权、数据库或资源依赖。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.common.schemas import OkResponse  # 引入 OkResponse，供下文使用。
from app.infra.database import get_session  # 取得请求级数据库会话。
from app.infra.llm.roles import list_model_role_options  # 引入 list_model_role_options，供下文使用。
from app.modules.auth.deps import get_current_user  # 引入 get_current_user，供下文使用。
from app.modules.auth.models import User  # 引入 User，供下文使用。

from .schemas import (  # 从 .schemas 引入下面这组依赖。
    ClearLocalVoiceProfilesResponse, ConsoleResponse, ImportBailianResponse, ModelCreate, ModelKey,
    ModelMetaResponse, ModelSaveResponse, ModelUpdate,
    PlatformCreate, PlatformDelete, PlatformKey, PlatformUpdate, RoleUpdate,
)  # 结束本组导入项。
from .service import ModelCatalogService, get_user_catalog  # 引入 ModelCatalogService，供下文使用。
from .repository import ModelCatalogRepository  # 引入 ModelCatalogRepository，供下文使用。

router = APIRouter(prefix="/api", tags=["模型"])  # 创建 APIRouter 实例，结果存入router。


def get_service(session: AsyncSession = Depends(get_session)) -> ModelCatalogService:  # 声明 get_service 入口，具体输入和返回值由签名约束。
    # 一个请求共享一个异步业务会话，依赖退出时归还连接。
    return ModelCatalogService(session)  # 返回创建 ModelCatalogService 实例。


@router.get("/meta/models", response_model=ModelMetaResponse, summary="获取按职责分组的模型选项")  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def list_models(  # 声明异步 list_models 入口，具体输入和返回值由签名约束。
    user: User = Depends(get_current_user), session: AsyncSession = Depends(get_session),  # 接收参数 _，类型由签名约束。
) -> ModelMetaResponse:  # 使用ModelMetaResponse作为当前表达式的输入。
    # 会话输入框消费可用模型。完整配置由设置页接口返回。
    catalog = await get_user_catalog(user.id)
    return ModelMetaResponse(  # 返回创建 ModelMetaResponse 实例。
        loaded_models=catalog.list_models(),  # 为调用传入 loaded_models。
        roles=catalog.list_roles(),  # 为调用传入 roles。
        role_options=list_model_role_options(catalog),  # 为调用传入 role_options。
        model_labels={entry.id: entry.display_name for entry in await ModelCatalogRepository(session).models(user.id)},  # 为调用传入 model_labels。
    )  # 结束 ModelMetaResponse 的参数列表。


@router.get("/models/list", response_model=ConsoleResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
# 声明异步 console 入口，具体输入和返回值由签名约束。
async def console(user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service)) -> ConsoleResponse:
    # 用已鉴权账户计算管理权限，控制台同时拿到模型、提供商能力和默认职责。
    return await service.get_console(user)  # 返回等待读取 console。


@router.post("/models/platforms/create", response_model=OkResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def create_platform(  # 声明异步 create_platform 入口，具体输入和返回值由签名约束。
    body: PlatformCreate, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),  # 接收参数 user，类型由签名约束。
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    await service.create_platform(user, body)  # 等待组装 platform完成。
    return OkResponse()  # 返回创建 OkResponse 实例。


@router.post("/models/platforms/update", response_model=ModelSaveResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def update_platform(  # 声明异步 update_platform 入口，具体输入和返回值由签名约束。
    body: PlatformUpdate, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),  # 接收参数 user，类型由签名约束。
) -> ModelSaveResponse:  # 使用ModelSaveResponse作为当前表达式的输入。
    return await service.update_platform(user, body)  # 返回等待update_platform 的结果。


@router.post("/models/platforms/delete", response_model=OkResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def delete_platform(  # 声明异步 delete_platform 入口，具体输入和返回值由签名约束。
    body: PlatformDelete, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    await service.delete_platform(user, body)  # 等待delete_platform 的结果完成。
    return OkResponse()  # 返回创建 OkResponse 实例。


@router.post("/models/platforms/import-bailian", response_model=ImportBailianResponse)
async def import_bailian(
    payload: PlatformKey, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),
) -> ImportBailianResponse:
    return await service.import_bailian(user, payload)


@router.post("/models/platforms/import-bailian-speech", response_model=ImportBailianResponse)
async def import_bailian_speech(
    body: PlatformKey, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),
) -> ImportBailianResponse:
    return await service.import_bailian(user, body, speech_only=True)


@router.post("/models/create", response_model=OkResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def create(  # 声明异步 create 入口，具体输入和返回值由签名约束。
    body: ModelCreate, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),  # 接收参数 user，类型由签名约束。
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    # 数据库写成功并更新本地目录后再返回，前端随后重新查询。
    await service.create(user, body)  # 等待create 的结果完成。
    return OkResponse()  # 返回创建 OkResponse 实例。


@router.post("/models/update", response_model=ModelSaveResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def update(  # 声明异步 update 入口，具体输入和返回值由签名约束。
    body: ModelUpdate, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),  # 接收参数 user，类型由签名约束。
) -> ModelSaveResponse:  # 使用ModelSaveResponse作为当前表达式的输入。
    return await service.update(user, body)  # 返回等待update 的结果。


@router.post("/models/delete", response_model=OkResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def delete(  # 按指定条件移除记录。
    body: ModelKey, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),  # 接收参数 user，类型由签名约束。
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    # 删除保护放在服务及数据库层，独立于前端确认框。
    await service.delete(user, body)  # 等待按指定条件移除记录完成。
    return OkResponse()  # 返回创建 OkResponse 实例。


@router.post("/models/clear-local-voice-profiles", response_model=ClearLocalVoiceProfilesResponse)
async def clear_local_voice_profiles(
    body: ModelKey,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> ClearLocalVoiceProfilesResponse:
    return await service.clear_local_voice_profiles(user, body)


@router.post("/models/set-role", response_model=OkResponse)  # 注册此 RPC 端点，由 FastAPI 应用鉴权与响应契约。
async def set_role(  # 声明异步 set_role 入口，具体输入和返回值由签名约束。
    body: RoleUpdate, user: User = Depends(get_current_user), service: ModelCatalogService = Depends(get_service),  # 接收参数 user，类型由签名约束。
) -> OkResponse:  # 使用OkResponse作为当前表达式的输入。
    # 仅切换指定职责，不会改变已经写入知识库的向量索引模型。
    await service.set_role(user, body)  # 等待set_role 的结果完成。
    return OkResponse()  # 返回创建 OkResponse 实例。
