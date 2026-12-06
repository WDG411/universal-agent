# 系统控制台统一门面（Facade）：按子域组合用户、角色、受控接口、系统提示词、公告与发信邮箱池服务。

from sqlalchemy.ext.asyncio import AsyncSession

from app.modules.auth.models import User

from .announcements_service import ConsoleAnnouncementsService
from .apis_service import ConsoleApisService, MANAGED_APIS
from .mail_service import ConsoleMailService
from .prompts_service import ConsolePromptsService
from .repository import ConsoleRepository, get_system_setting, upsert_system_setting
from .roles_service import ADMIN_CORE_PERMISSIONS, ConsoleRolesService, permission_group
from .schemas import (
    AnnouncementItem,
    ConsoleUserItem,
    CreateAnnouncementRequest,
    CreateMailAccountRequest,
    CreateRoleRequest,
    DeleteAnnouncementRequest,
    DeleteMailAccountRequest,
    DeleteRoleRequest,
    DeleteUserRequest,
    MailAccountItem,
    ManagedApiItem,
    PermissionItem,
    ResetSystemPromptRequest,
    RevokeSessionsResponse,
    RevokeUserSessionsRequest,
    RoleItem,
    SetUserRolesRequest,
    SetUserStatusRequest,
    SystemPromptItem,
    TestMailAccountRequest,
    ToggleAnnouncementRequest,
    ToggleMailAccountRequest,
    ToggleManagedApiRequest,
    UpdateAnnouncementRequest,
    UpdateMailAccountRequest,
    UpdateRoleRequest,
    UpdateSystemPromptRequest,
    UpdateUserRequest,
)
from .users_service import ConsoleUsersService

__all__ = [
    "ADMIN_CORE_PERMISSIONS",
    "ConsoleService",
    "get_system_setting",
    "permission_group",
    "upsert_system_setting",
]


class ConsoleService:
    """控制台应用服务门面：向路由层与测试提供稳定入口，内部委派至各高内聚子域服务。"""

    _MANAGED_APIS = MANAGED_APIS

    def __init__(self, session: AsyncSession) -> None:
        self.repo = ConsoleRepository(session)

    @property
    def repo(self) -> ConsoleRepository:
        return self._repo

    @repo.setter
    def repo(self, value: ConsoleRepository) -> None:
        self._repo = value
        self.users = ConsoleUsersService(value)
        self.roles = ConsoleRolesService(value)
        self.apis = ConsoleApisService(value)
        self.prompts = ConsolePromptsService(value)
        self.announcements = ConsoleAnnouncementsService(value)
        self.mail = ConsoleMailService(value)

    # 用户管理
    async def list_users(self) -> list[ConsoleUserItem]:
        return await self.users.list_users()

    async def update_user(self, actor: User, request: UpdateUserRequest) -> ConsoleUserItem:
        return await self.users.update_user(actor, request)

    async def set_user_status(self, actor: User, request: SetUserStatusRequest) -> ConsoleUserItem:
        return await self.users.set_user_status(actor, request)

    async def revoke_user_sessions(
        self, actor: User, request: RevokeUserSessionsRequest,
    ) -> RevokeSessionsResponse:
        return await self.users.revoke_user_sessions(actor, request)

    async def delete_user(self, actor: User, request: DeleteUserRequest) -> None:
        await self.users.delete_user(actor, request)

    async def set_user_roles(self, actor: User, request: SetUserRolesRequest) -> ConsoleUserItem:
        return await self.users.set_user_roles(actor, request)

    # RBAC 角色与权限管理
    async def list_permissions(self) -> list[PermissionItem]:
        return await self.roles.list_permissions()

    async def list_roles(self) -> list[RoleItem]:
        return await self.roles.list_roles()

    async def create_role(self, actor: User, request: CreateRoleRequest) -> RoleItem:
        return await self.roles.create_role(actor, request)

    async def update_role(self, actor: User, request: UpdateRoleRequest) -> RoleItem:
        return await self.roles.update_role(actor, request)

    async def delete_role(self, actor: User, request: DeleteRoleRequest) -> None:
        await self.roles.delete_role(actor, request)

    # 受控接口管理
    async def list_managed_apis(self) -> list[ManagedApiItem]:
        return await self.apis.list_managed_apis(getter=get_system_setting)

    async def toggle_managed_api(self, actor: User, request: ToggleManagedApiRequest) -> ManagedApiItem:
        return await self.apis.toggle_managed_api(actor, request, upserter=upsert_system_setting)

    # 系统提示词管理
    async def list_prompts(self) -> list[SystemPromptItem]:
        return await self.prompts.list_prompts()

    async def update_prompt(self, actor: User, request: UpdateSystemPromptRequest) -> SystemPromptItem:
        return await self.prompts.update_prompt(actor, request)

    async def reset_prompt(self, actor: User, request: ResetSystemPromptRequest) -> SystemPromptItem:
        return await self.prompts.reset_prompt(actor, request)

    # 系统公告管理
    async def list_announcements(self, *, published_only: bool = False) -> list[AnnouncementItem]:
        return await self.announcements.list_announcements(published_only=published_only)

    async def create_announcement(self, actor: User, request: CreateAnnouncementRequest) -> AnnouncementItem:
        return await self.announcements.create_announcement(actor, request)

    async def update_announcement(self, actor: User, request: UpdateAnnouncementRequest) -> AnnouncementItem:
        return await self.announcements.update_announcement(actor, request)

    async def toggle_announcement(self, actor: User, request: ToggleAnnouncementRequest) -> AnnouncementItem:
        return await self.announcements.toggle_announcement(actor, request)

    async def delete_announcement(self, actor: User, request: DeleteAnnouncementRequest) -> None:
        await self.announcements.delete_announcement(actor, request)

    # 发信邮箱池管理
    async def list_mail_accounts(self) -> list[MailAccountItem]:
        return await self.mail.list_mail_accounts()

    async def create_mail_account(self, actor: User, request: CreateMailAccountRequest) -> MailAccountItem:
        return await self.mail.create_mail_account(actor, request)

    async def update_mail_account(self, actor: User, request: UpdateMailAccountRequest) -> MailAccountItem:
        return await self.mail.update_mail_account(actor, request)

    async def toggle_mail_account(self, actor: User, request: ToggleMailAccountRequest) -> MailAccountItem:
        return await self.mail.toggle_mail_account(actor, request)

    async def delete_mail_account(self, actor: User, request: DeleteMailAccountRequest) -> None:
        await self.mail.delete_mail_account(actor, request)

    async def test_mail_account(self, actor: User, request: TestMailAccountRequest) -> MailAccountItem:
        return await self.mail.test_mail_account(actor, request)
