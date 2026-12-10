# 提供运行时职责目录与设置控制台。两者共享数据库版本，写入统一经过服务层授权。

from fastapi import APIRouter, Depends, Header, Query
from sqlalchemy.ext.asyncio import AsyncSession

from app.common.schemas import OkResponse
from app.core.crypto import CLIENT_PUBKEY_HEADER, seal_secret_for_client
from app.infra.database import get_session
from app.modules.auth.deps import get_current_user
from app.modules.auth.models import User

from .schemas import (
    BailianPlatformQuotasResponse,
    ClearLocalVoiceProfilesResponse,
    ConsoleResponse,
    ImportBailianResponse,
    ModelCreate,
    ModelKey,
    ModelMetaResponse,
    ModelSaveResponse,
    ModelUpdate,
    PlatformCreate,
    PlatformDelete,
    PlatformKey,
    PlatformQuotaQuery,
    PlatformUpdate,
    RoleUpdate,
)
from .service import ModelCatalogService

router = APIRouter(prefix="/api", tags=["模型"])


def get_service(session: AsyncSession = Depends(get_session)) -> ModelCatalogService:
    return ModelCatalogService(session)


@router.get("/meta/models", response_model=ModelMetaResponse, summary="获取按职责分组的模型选项")
async def list_models(
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> ModelMetaResponse:
    return await service.get_metadata(user.id)


@router.get("/models/list", response_model=ConsoleResponse)
async def console(
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
    include_secrets: bool = Query(default=True, description="是否返回平台加密 API Key；首屏自动选角传 false 避免下发凭据"),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> ConsoleResponse:
    response = await service.get_console(user)
    if not include_secrets:
        stripped = [platform.model_copy(update={"api_key": None}) for platform in response.platforms]
        return response.model_copy(update={"platforms": stripped})
    if not client_pubkey:
        return response
    sealed_platforms = [
        platform.model_copy(update={"api_key": seal_secret_for_client(platform.api_key, client_pubkey)})
        for platform in response.platforms
    ]
    return response.model_copy(update={"platforms": sealed_platforms})


@router.post("/models/platforms/create", response_model=OkResponse)
async def create_platform(
    body: PlatformCreate,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> OkResponse:
    await service.create_platform(user, body)
    return OkResponse()


@router.post("/models/platforms/update", response_model=ModelSaveResponse)
async def update_platform(
    body: PlatformUpdate,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> ModelSaveResponse:
    return await service.update_platform(user, body)


@router.post("/models/platforms/delete", response_model=OkResponse)
async def delete_platform(
    body: PlatformDelete,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> OkResponse:
    await service.delete_platform(user, body)
    return OkResponse()


@router.post("/models/platforms/import-bailian", response_model=ImportBailianResponse)
async def import_bailian(
    payload: PlatformKey,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> ImportBailianResponse:
    return await service.import_bailian(user, payload)


@router.post("/models/platforms/import-bailian-speech", response_model=ImportBailianResponse)
async def import_bailian_speech(
    body: PlatformKey,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> ImportBailianResponse:
    return await service.import_bailian(user, body, speech_only=True)


@router.post("/models/platforms/quotas", response_model=BailianPlatformQuotasResponse)
async def platform_quotas(
    body: PlatformQuotaQuery,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> BailianPlatformQuotasResponse:
    return await service.get_bailian_quotas(user, body)


@router.post("/models/create", response_model=OkResponse)
async def create(
    body: ModelCreate,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> OkResponse:
    await service.create(user, body)
    return OkResponse()


@router.post("/models/update", response_model=ModelSaveResponse)
async def update(
    body: ModelUpdate,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> ModelSaveResponse:
    return await service.update(user, body)


@router.post("/models/delete", response_model=OkResponse)
async def delete(
    body: ModelKey,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> OkResponse:
    await service.delete(user, body)
    return OkResponse()


@router.post("/models/clear-local-voice-profiles", response_model=ClearLocalVoiceProfilesResponse)
async def clear_local_voice_profiles(
    body: ModelKey,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> ClearLocalVoiceProfilesResponse:
    return await service.clear_local_voice_profiles(user, body)


@router.post("/models/set-role", response_model=OkResponse)
async def set_role(
    body: RoleUpdate,
    user: User = Depends(get_current_user),
    service: ModelCatalogService = Depends(get_service),
) -> OkResponse:
    await service.set_role(user, body)
    return OkResponse()
