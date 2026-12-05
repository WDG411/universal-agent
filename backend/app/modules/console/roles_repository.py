# 控制台 RBAC 角色与权限数据访问子仓储：权限查询、角色 CRUD 与用户角色绑定。

from datetime import datetime, timezone

from sqlalchemy import delete, func, select
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.redis import cache_delete, rbac_role_perms_key, rbac_user_roles_key
from app.modules.auth.models import Permission, Role, RolePermission, UserRole

from .schemas import RoleItem
from .users_repository import pick_primary_role


class ConsoleRolesRepository:
    session: AsyncSession

    async def list_permissions(self) -> list[Permission]:
        return list((await self.session.scalars(select(Permission).order_by(Permission.code.asc()))).all())

    async def existing_permission_codes(self, codes: set[str]) -> set[str]:
        if not codes:
            return set()
        rows = (await self.session.scalars(select(Permission.code).where(Permission.code.in_(codes)))).all()
        return set(rows)

    async def existing_role_codes(self, codes: set[str]) -> set[str]:
        if not codes:
            return set()
        rows = (await self.session.scalars(select(Role.code).where(Role.code.in_(codes)))).all()
        return set(rows)

    async def get_role(self, code: str) -> Role | None:
        return await self.session.get(Role, code)

    async def list_roles(self) -> list[RoleItem]:
        roles = list((await self.session.scalars(select(Role).order_by(Role.is_system.desc(), Role.code.asc()))).all())
        if not roles:
            return []
        role_codes = [r.code for r in roles]

        perm_rows = (
            await self.session.execute(
                select(RolePermission.role_code, RolePermission.permission_code)
                .where(RolePermission.role_code.in_(role_codes))
                .order_by(RolePermission.permission_code.asc())
            )
        ).all()
        perms_by_role: dict[str, list[str]] = {}
        for role_code, perm_code in perm_rows:
            perms_by_role.setdefault(role_code, []).append(perm_code)

        user_counts = (
            await self.session.execute(
                select(UserRole.role_code, func.count(UserRole.user_id))
                .where(UserRole.role_code.in_(role_codes))
                .group_by(UserRole.role_code)
            )
        ).all()
        counts_by_role = {role_code: int(count) for role_code, count in user_counts}

        return [
            RoleItem(
                code=r.code,
                name=r.name,
                description=r.description,
                is_system=r.is_system,
                permissions=perms_by_role.get(r.code, []),
                user_count=counts_by_role.get(r.code, 0),
                created_at=r.created_at,
            )
            for r in roles
        ]

    async def get_role_item(self, code: str) -> RoleItem | None:
        role = await self.get_role(code)
        if role is None:
            return None
        permissions = list(
            (
                await self.session.scalars(
                    select(RolePermission.permission_code)
                    .where(RolePermission.role_code == code)
                    .order_by(RolePermission.permission_code.asc())
                )
            ).all()
        )
        user_count = int(
            await self.session.scalar(
                select(func.count(UserRole.user_id)).where(UserRole.role_code == code)
            )
            or 0
        )
        return RoleItem(
            code=role.code,
            name=role.name,
            description=role.description,
            is_system=role.is_system,
            permissions=permissions,
            user_count=user_count,
            created_at=role.created_at,
        )

    async def create_role(
        self, *, code: str, name: str, description: str, permissions: list[str],
    ) -> RoleItem:
        now = datetime.now(timezone.utc)
        role = Role(
            code=code,
            name=name.strip(),
            description=description.strip(),
            is_system=False,
            created_at=now,
        )
        self.session.add(role)
        await self.session.flush()
        for perm_code in sorted(set(permissions)):
            self.session.add(RolePermission(role_code=code, permission_code=perm_code))
        await self.session.commit()
        await cache_delete(rbac_role_perms_key(code))
        item = await self.get_role_item(code)
        assert item is not None
        return item

    async def update_role(
        self, role: Role, *, name: str, description: str, permissions: list[str],
    ) -> RoleItem:
        role.name = name.strip()
        role.description = description.strip()
        await self.session.execute(delete(RolePermission).where(RolePermission.role_code == role.code))
        for perm_code in sorted(set(permissions)):
            self.session.add(RolePermission(role_code=role.code, permission_code=perm_code))
        await self.session.commit()
        await cache_delete(rbac_role_perms_key(role.code))
        item = await self.get_role_item(role.code)
        assert item is not None
        return item

    async def delete_role(self, role: Role) -> None:
        role_code = role.code
        await self.session.execute(delete(RolePermission).where(RolePermission.role_code == role_code))
        await self.session.execute(delete(UserRole).where(UserRole.role_code == role_code))
        await self.session.delete(role)
        await self.session.commit()
        await cache_delete(rbac_role_perms_key(role_code))

    async def get_user_roles(self, user_id: int) -> list[str]:
        return list(
            (
                await self.session.scalars(
                    select(UserRole.role_code)
                    .where(UserRole.user_id == user_id)
                    .order_by(UserRole.role_code.asc())
                )
            ).all()
        )

    async def count_users_with_role(self, role_code: str) -> int:
        return int(
            await self.session.scalar(
                select(func.count(UserRole.user_id)).where(UserRole.role_code == role_code)
            )
            or 0
        )

    async def set_user_roles(self, user_id: int, role_codes: list[str]) -> None:
        primary = pick_primary_role(role_codes)
        await self.session.execute(delete(UserRole).where(UserRole.user_id == user_id))
        self.session.add(UserRole(user_id=user_id, role_code=primary))
        await self.session.commit()
        await cache_delete(rbac_user_roles_key(user_id))
