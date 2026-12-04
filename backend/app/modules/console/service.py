# 系统控制台应用服务：封装用户管理、RBAC 角色权限、受控接口与系统公告业务规则。

from anyio import to_thread
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ConflictError, ForbiddenError, NotFoundError
from app.core.logging import get_logger
from app.core.security import hash_password
from app.modules.auth.models import User

from .repository import (
    ConsoleRepository,
    REGISTRATION_ENABLED_KEY,
    get_system_setting,
    pick_primary_role,
    upsert_system_setting,
)
from .schemas import (
    AnnouncementItem,
    ConsoleUserItem,
    CreateAnnouncementRequest,
    CreateRoleRequest,
    DeleteAnnouncementRequest,
    DeleteRoleRequest,
    ManagedApiItem,
    PermissionItem,
    RevokeSessionsResponse,
    RevokeUserSessionsRequest,
    RoleItem,
    SetUserRolesRequest,
    SetUserStatusRequest,
    ToggleAnnouncementRequest,
    ToggleManagedApiRequest,
    UpdateAnnouncementRequest,
    UpdateRoleRequest,
    UpdateUserRequest,
)

logger = get_logger(__name__)

# 防止管理员误操作清空自身管理权限导致全站锁死
ADMIN_CORE_PERMISSIONS: frozenset[str] = frozenset({
    "console:access",
    "console:users:read",
    "console:users:assign_roles",
    "console:roles:read",
    "console:roles:write",
})


def _permission_group(code: str) -> str:
    if code == "console:access":
        return "控制台入口"
    if code.startswith("console:users:"):
        return "用户管理"
    if code.startswith("console:roles:"):
        return "角色管理"
    if code.startswith("console:apis:"):
        return "接口管理"
    if code.startswith("console:announcements:"):
        return "公告管理"
    return "系统治理"


class ConsoleService:
    def __init__(self, session: AsyncSession) -> None:
        self.repo = ConsoleRepository(session)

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
        if request.password:
            password_hash = await to_thread.run_sync(hash_password, request.password)

        revoked = await self.repo.update_user(
            target,
            username=next_username,
            status=request.status,
            role_code=request.role_code,
            password_hash=password_hash,
        )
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
        logger.info("管理员更新用户角色", actor_id=actor.id, target_user_id=target.id, role=next_role)
        updated = await self.repo.get_user_item(target.id)
        if updated is None:
            raise NotFoundError("用户不存在", code="USER_NOT_FOUND")
        return updated

    # -------------------------------------------------------------------------
    # RBAC 角色与权限管理
    # -------------------------------------------------------------------------

    async def list_permissions(self) -> list[PermissionItem]:
        rows = await self.repo.list_permissions()
        return [
            PermissionItem(code=p.code, group=_permission_group(p.code), description=p.description)
            for p in rows
        ]

    async def list_roles(self) -> list[RoleItem]:
        return await self.repo.list_roles()

    async def _validate_permissions(self, permissions: list[str]) -> list[str]:
        unique = sorted(set(permissions))
        if not unique:
            return []
        existing = await self.repo.existing_permission_codes(set(unique))
        missing = sorted(set(unique) - existing)
        if missing:
            raise NotFoundError(f"权限点不存在：{', '.join(missing)}", code="PERMISSION_NOT_FOUND")
        return unique

    async def create_role(self, actor: User, request: CreateRoleRequest) -> RoleItem:
        if await self.repo.get_role(request.code) is not None:
            raise ConflictError(f"角色标识 {request.code} 已存在", code="ROLE_ALREADY_EXISTS")
        perms = await self._validate_permissions(request.permissions)
        created = await self.repo.create_role(
            code=request.code,
            name=request.name,
            description=request.description,
            permissions=perms,
        )
        logger.info("管理员新建角色", actor_id=actor.id, role_code=created.code, permissions=perms)
        return created

    async def update_role(self, actor: User, request: UpdateRoleRequest) -> RoleItem:
        role = await self.repo.get_role(request.code)
        if role is None:
            raise NotFoundError("角色不存在", code="ROLE_NOT_FOUND")
        perms = await self._validate_permissions(request.permissions)
        if role.code == "admin":
            missing_core = sorted(ADMIN_CORE_PERMISSIONS - set(perms))
            if missing_core:
                raise ConflictError(
                    "内置管理员角色必须保留控制台与角色管理核心权限",
                    code="ADMIN_CORE_PERMISSION_REQUIRED",
                )
        updated = await self.repo.update_role(
            role,
            name=request.name,
            description=request.description,
            permissions=perms,
        )
        logger.info("管理员更新角色权限", actor_id=actor.id, role_code=updated.code, permissions=perms)
        return updated

    async def delete_role(self, actor: User, request: DeleteRoleRequest) -> None:
        role = await self.repo.get_role(request.code)
        if role is None:
            raise NotFoundError("角色不存在", code="ROLE_NOT_FOUND")
        if role.is_system:
            raise ConflictError("不能删除系统内置角色", code="CANNOT_DELETE_SYSTEM_ROLE")
        await self.repo.delete_role(role)
        logger.info("管理员删除自定义角色", actor_id=actor.id, role_code=request.code)

    # -------------------------------------------------------------------------
    # 受控接口管理
    # -------------------------------------------------------------------------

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

    # -------------------------------------------------------------------------
    # 系统公告管理
    # -------------------------------------------------------------------------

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
