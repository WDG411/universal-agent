# 控制台 RBAC 角色与权限子域服务：权限点分组清单、自定义角色 CRUD、Redis 热点缓存与管理员核心权限防锁死保护。

from app.core.exceptions import ConflictError, NotFoundError
from app.core.logging import get_logger
from app.infra.redis import (
    CONSOLE_LIST_CACHE_TTL_SECONDS,
    CONSOLE_STATIC_CACHE_TTL_SECONDS,
    cache_delete,
    cache_get_json,
    cache_set_json,
    console_permissions_key,
    console_roles_key,
)
from app.modules.auth.models import User

from .repository import ConsoleRepository
from .schemas import CreateRoleRequest, DeleteRoleRequest, PermissionItem, RoleItem, UpdateRoleRequest

logger = get_logger(__name__)

# 防止管理员误操作清空自身管理权限导致全站锁死
ADMIN_CORE_PERMISSIONS: frozenset[str] = frozenset({
    "console:access",
    "console:users:read",
    "console:users:assign_roles",
    "console:roles:read",
    "console:roles:write",
})


def permission_group(code: str) -> str:
    if code == "console:access":
        return "控制台入口"
    if code.startswith("console:analytics:"):
        return "数据大屏"
    if code.startswith("console:users:"):
        return "用户管理"
    if code.startswith("console:roles:"):
        return "角色管理"
    if code.startswith("console:apis:"):
        return "接口管理"
    if code.startswith("console:announcements:"):
        return "公告管理"
    if code.startswith("console:mail:"):
        return "邮箱管理"
    return "系统治理"


class ConsoleRolesService:
    """封装 RBAC 角色与权限绑定管理用例（读走 Redis 缓存，变更精准失效）。"""

    def __init__(self, repo: ConsoleRepository) -> None:
        self.repo = repo

    async def list_permissions(self) -> list[PermissionItem]:
        cache_k = console_permissions_key()
        cached = await cache_get_json(cache_k)
        if isinstance(cached, list):
            try:
                return [PermissionItem.model_validate(item) for item in cached]
            except Exception:
                pass
        rows = await self.repo.list_permissions()
        items = [
            PermissionItem(code=p.code, group=permission_group(p.code), description=p.description)
            for p in rows
        ]
        await cache_set_json(
            cache_k,
            [item.model_dump(mode="json") for item in items],
            ttl_seconds=CONSOLE_STATIC_CACHE_TTL_SECONDS,
        )
        return items

    async def list_roles(self) -> list[RoleItem]:
        cache_k = console_roles_key()
        cached = await cache_get_json(cache_k)
        if isinstance(cached, list):
            try:
                return [RoleItem.model_validate(item) for item in cached]
            except Exception:
                pass
        items = await self.repo.list_roles()
        await cache_set_json(
            cache_k,
            [item.model_dump(mode="json") for item in items],
            ttl_seconds=CONSOLE_LIST_CACHE_TTL_SECONDS,
        )
        return items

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
        await cache_delete(console_roles_key())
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
        await cache_delete(console_roles_key())
        logger.info("管理员更新角色权限", actor_id=actor.id, role_code=updated.code, permissions=perms)
        return updated

    async def delete_role(self, actor: User, request: DeleteRoleRequest) -> None:
        role = await self.repo.get_role(request.code)
        if role is None:
            raise NotFoundError("角色不存在", code="ROLE_NOT_FOUND")
        if role.is_system:
            raise ConflictError("不能删除系统内置角色", code="CANNOT_DELETE_SYSTEM_ROLE")
        await self.repo.delete_role(role)
        await cache_delete(console_roles_key())
        logger.info("管理员删除自定义角色", actor_id=actor.id, role_code=request.code)
