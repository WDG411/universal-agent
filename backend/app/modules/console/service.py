# 系统控制台应用服务：封装用户管理业务规则与保护约束。

from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ConflictError, NotFoundError
from app.core.logging import get_logger
from app.modules.auth.models import User

from .repository import ConsoleRepository, REGISTRATION_ENABLED_KEY, get_system_setting, upsert_system_setting
from .schemas import (
    AnnouncementItem,
    CreateAnnouncementRequest,
    DeleteAnnouncementRequest,
    ToggleAnnouncementRequest,
    UpdateAnnouncementRequest,
    ManagedApiItem,
    ToggleManagedApiRequest,
    ConsoleUserItem,
    RevokeSessionsResponse,
    RevokeUserSessionsRequest,
    SetUserStatusRequest,
)

logger = get_logger(__name__)


class ConsoleService:
    def __init__(self, session: AsyncSession) -> None:
        self.repo = ConsoleRepository(session)

    async def list_users(self) -> list[ConsoleUserItem]:
        return await self.repo.list_users()

    async def set_user_status(self, actor: User, request: SetUserStatusRequest) -> ConsoleUserItem:
        if request.user_id == actor.id and request.status == "disabled":
            raise ConflictError("不能禁用当前登录的管理员账号", code="CANNOT_DISABLE_SELF")
        target = await self.repo.get_user(request.user_id)
        if target is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")
        revoked = await self.repo.set_user_status(target, request.status)
        logger.info(
            "管理员变更账号状态",
            actor_id=actor.id,
            target_user_id=target.id,
            status=request.status,
            revoked_sessions=revoked,
        )
        updated = await self.repo.get_user_item(target.id)
        if updated is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")
        return updated

    async def revoke_user_sessions(
        self, actor: User, request: RevokeUserSessionsRequest,
    ) -> RevokeSessionsResponse:
        target = await self.repo.get_user(request.user_id)
        if target is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")
        revoked = await self.repo.revoke_user_sessions(target.id)
        logger.info(
            "管理员强制下线账号会话",
            actor_id=actor.id,
            target_user_id=target.id,
            revoked_sessions=revoked,
        )
        return RevokeSessionsResponse(revoked_sessions=revoked)


    _MANAGED_APIS = (
        {
            "key": REGISTRATION_ENABLED_KEY,
            "method": "POST",
            "path": "/api/auth/register",
            "name": "用户注册接口",
            "description": "关闭后禁止新账号注册，登录页自动隐藏创建账号入口，已注册用户不受影响。",
            "default": True,
        },
    )

    async def list_managed_apis(self) -> list[ManagedApiItem]:
        items: list[ManagedApiItem] = []
        for meta in self._MANAGED_APIS:
            record = await get_system_setting(self.repo.session, meta["key"])
            enabled = bool(record.value) if record is not None else bool(meta["default"])
            items.append(
                ManagedApiItem(
                    key=meta["key"],
                    method=meta["method"],
                    path=meta["path"],
                    name=meta["name"],
                    description=meta["description"],
                    enabled=enabled,
                    updated_at=record.updated_at if record is not None else None,
                )
            )
        return items

    async def toggle_managed_api(self, actor: User, request: ToggleManagedApiRequest) -> ManagedApiItem:
        meta = next((item for item in self._MANAGED_APIS if item["key"] == request.key), None)
        if meta is None:
            raise NotFoundError("受控接口配置不存在", code="MANAGED_API_NOT_FOUND")
        record = await upsert_system_setting(
            self.repo.session, request.key, bool(request.enabled), updated_by=actor.id,
        )
        logger.info("管理员切换系统接口开关", actor_id=actor.id, key=request.key, enabled=request.enabled)
        return ManagedApiItem(
            key=meta["key"],
            method=meta["method"],
            path=meta["path"],
            name=meta["name"],
            description=meta["description"],
            enabled=bool(record.value),
            updated_at=record.updated_at,
        )

    async def list_announcements(self, *, published_only: bool = False) -> list[AnnouncementItem]:
        rows = await self.repo.list_announcements(published_only=published_only)
        return [AnnouncementItem.model_validate(row) for row in rows]

    async def create_announcement(self, actor: User, request: CreateAnnouncementRequest) -> AnnouncementItem:
        record = await self.repo.create_announcement(
            title=request.title,
            content=request.content,
            level=request.level,
            published=request.published,
            created_by=actor.id,
        )
        logger.info("管理员新建公告", actor_id=actor.id, announcement_id=str(record.id), published=record.published)
        return AnnouncementItem.model_validate(record)

    async def update_announcement(self, actor: User, request: UpdateAnnouncementRequest) -> AnnouncementItem:
        record = await self.repo.get_announcement(request.id)
        if record is None:
            raise NotFoundError("公告不存在", code="ANNOUNCEMENT_NOT_FOUND")
        updated = await self.repo.update_announcement(
            record,
            title=request.title,
            content=request.content,
            level=request.level,
            published=request.published,
        )
        logger.info("管理员更新公告", actor_id=actor.id, announcement_id=str(updated.id))
        return AnnouncementItem.model_validate(updated)

    async def toggle_announcement(self, actor: User, request: ToggleAnnouncementRequest) -> AnnouncementItem:
        record = await self.repo.get_announcement(request.id)
        if record is None:
            raise NotFoundError("公告不存在", code="ANNOUNCEMENT_NOT_FOUND")
        updated = await self.repo.toggle_announcement(record, request.published)
        logger.info("管理员切换公告发布状态", actor_id=actor.id, announcement_id=str(updated.id), published=updated.published)
        return AnnouncementItem.model_validate(updated)

    async def delete_announcement(self, actor: User, request: DeleteAnnouncementRequest) -> None:
        record = await self.repo.get_announcement(request.id)
        if record is None:
            raise NotFoundError("公告不存在", code="ANNOUNCEMENT_NOT_FOUND")
        await self.repo.delete_announcement(record)
        logger.info("管理员删除公告", actor_id=actor.id, announcement_id=str(request.id))
