# 控制台用户治理子域服务：用户列表、资料与密码编辑、启停状态、会话强制下线、账号删除与角色分配。

from anyio import to_thread

from app.core.exceptions import ConflictError, ForbiddenError, NotFoundError
from app.core.logging import get_logger
from app.core.security import decrypt_password, hash_password
from app.infra.mail import normalize_email
from app.infra.redis import cache_delete, console_roles_key
from app.modules.auth.models import User

from .repository import ConsoleRepository, pick_primary_role
from .schemas import (
    ConsoleUserItem,
    DeleteUserRequest,
    RevokeSessionsResponse,
    RevokeUserSessionsRequest,
    SetUserRolesRequest,
    SetUserStatusRequest,
    UpdateUserRequest,
)

logger = get_logger(__name__)


class ConsoleUsersService:
    """封装控制台用户管理用例与防自锁业务规则。"""

    def __init__(self, repo: ConsoleRepository) -> None:
        self.repo = repo

    async def list_users(self) -> list[ConsoleUserItem]:
        return await self.repo.list_users()

    async def update_user(self, actor: User, request: UpdateUserRequest) -> ConsoleUserItem:
        target = await self.repo.get_user(request.user_id)
        if target is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")

        next_username = request.username.strip()
        if len(next_username) < 2:
            raise ConflictError("用户名长度不能少于 2 个字符", code="INVALID_USERNAME")
        if next_username != target.username:
            dup = await self.repo.get_user_by_username(next_username)
            if dup is not None and dup.id != target.id:
                raise ConflictError("该用户名已被其他账号占用", code="USERNAME_TAKEN")

        next_email = normalize_email(request.email)
        if next_email != target.email:
            dup_email = await self.repo.get_user_by_email(next_email)
            if dup_email is not None and dup_email.id != target.id:
                raise ConflictError("该邮箱已被其他账号占用", code="EMAIL_TAKEN")

        if target.id == actor.id and request.status == "disabled":
            raise ConflictError("不能禁用当前登录的管理员账号", code="CANNOT_DISABLE_SELF")

        existing_roles = await self.repo.existing_role_codes({request.role_code})
        if request.role_code not in existing_roles:
            raise NotFoundError(f"角色不存在：{request.role_code}", code="ROLE_NOT_FOUND")

        current_roles = await self.repo.get_user_roles(target.id)
        current_primary = pick_primary_role(current_roles)
        if request.role_code != current_primary and not actor.has_permission("console:users:assign_roles"):
            raise ForbiddenError("无权修改用户角色", code="PERMISSION_DENIED")

        if target.id == actor.id and "admin" in current_roles and request.role_code != "admin":
            raise ConflictError("不能移除当前登录账号自身的管理员角色", code="CANNOT_REVOKE_OWN_ADMIN")

        if "admin" in current_roles and request.role_code != "admin":
            admin_count = await self.repo.count_users_with_role("admin")
            if admin_count <= 1:
                raise ConflictError("系统至少需要保留一名管理员", code="LAST_ADMIN_REQUIRED")

        password_hash: str | None = None
        current_plain = decrypt_password(target.password_hash)
        if request.password and request.password != current_plain:
            password_hash = await to_thread.run_sync(hash_password, request.password)

        # 仅在实际变更其他用户密码时自动撤销其全部在线登录会话，避免编辑其他资料时误踢下线
        revoke_on_reset = bool(password_hash and target.id != actor.id)
        revoked = await self.repo.update_user(
            target,
            username=next_username,
            email=next_email,
            status=request.status,
            role_code=request.role_code,
            password_hash=password_hash,
            revoke_sessions=revoke_on_reset,
        )
        if request.role_code != current_primary:
            await cache_delete(console_roles_key())
        logger.info(
            "管理员编辑用户信息",
            actor_id=actor.id,
            target_user_id=target.id,
            role=request.role_code,
            status=request.status,
            password_reset=bool(password_hash),
            revoked_sessions=revoked,
        )
        updated = await self.repo.get_user_item(target.id)
        if updated is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")
        return updated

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

    async def delete_user(self, actor: User, request: DeleteUserRequest) -> None:
        if request.user_id == actor.id:
            raise ConflictError("不能删除当前登录的管理员账号", code="CANNOT_DELETE_SELF")
        target = await self.repo.get_user(request.user_id)
        if target is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")
        current_roles = await self.repo.get_user_roles(target.id)
        if "admin" in current_roles:
            admin_count = await self.repo.count_users_with_role("admin")
            if admin_count <= 1:
                raise ConflictError("系统至少需要保留一名管理员", code="LAST_ADMIN_REQUIRED")
        revoked = await self.repo.delete_user(target)
        await cache_delete(console_roles_key())
        logger.info(
            "管理员永久删除用户账号",
            actor_id=actor.id,
            target_user_id=target.id,
            username=target.username,
            revoked_sessions=revoked,
        )

    async def set_user_roles(self, actor: User, request: SetUserRolesRequest) -> ConsoleUserItem:
        target = await self.repo.get_user(request.user_id)
        if target is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")

        next_role = pick_primary_role(list(dict.fromkeys(request.role_codes)))
        existing_roles = await self.repo.existing_role_codes({next_role})
        if next_role not in existing_roles:
            raise NotFoundError(f"角色不存在：{next_role}", code="ROLE_NOT_FOUND")

        current_roles = await self.repo.get_user_roles(target.id)
        if target.id == actor.id and "admin" in current_roles and next_role != "admin":
            raise ConflictError("不能移除当前登录账号自身的管理员角色", code="CANNOT_REVOKE_OWN_ADMIN")

        if "admin" in current_roles and next_role != "admin":
            admin_count = await self.repo.count_users_with_role("admin")
            if admin_count <= 1:
                raise ConflictError("系统至少需要保留一名管理员", code="LAST_ADMIN_REQUIRED")

        await self.repo.set_user_roles(target.id, [next_role])
        await cache_delete(console_roles_key())
        logger.info("管理员更新用户角色", actor_id=actor.id, target_user_id=target.id, role=next_role)
        updated = await self.repo.get_user_item(target.id)
        if updated is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")
        return updated
