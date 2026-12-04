# 系统控制台应用服务：封装用户管理业务规则与保护约束。

from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ConflictError, NotFoundError
from app.core.logging import get_logger
from app.modules.auth.models import User

from .repository import ConsoleRepository
from .schemas import (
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
