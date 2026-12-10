"""控制台发信邮箱池管理子路由。"""

from fastapi import APIRouter, Depends, Header

from app.common.schemas import OkResponse
from app.core.crypto import CLIENT_PUBKEY_HEADER, decrypt_key, encrypt_key, seal_secret_for_client
from app.infra.idempotency import optional_idempotency_key, run_idempotent
from app.modules.auth.deps import require_permission
from app.modules.auth.models import User

from ..schemas import (
    CreateMailAccountRequest,
    DeleteMailAccountRequest,
    MailAccountItem,
    TestMailAccountRequest,
    ToggleMailAccountRequest,
    UpdateMailAccountRequest,
)
from ..service import ConsoleService
from .deps import get_console_service

router = APIRouter()


def _seal_mail_password(item: MailAccountItem, client_pubkey: str | None) -> MailAccountItem:
    if not client_pubkey or item.password is None:
        return item
    return item.model_copy(update={"password": seal_secret_for_client(item.password, client_pubkey)})


@router.get(
    "/mail-accounts",
    response_model=list[MailAccountItem],
    dependencies=[Depends(require_permission("console:mail:read"))],
    summary="获取发信邮箱池清单",
)
async def list_mail_accounts(
    service: ConsoleService = Depends(get_console_service),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> list[MailAccountItem]:
    items = await service.list_mail_accounts()
    return [_seal_mail_password(item, client_pubkey) for item in items]


@router.post("/mail-accounts/create", response_model=MailAccountItem, summary="新增发信邮箱")
async def create_mail_account(
    request: CreateMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
    idempotency_key: str | None = Depends(optional_idempotency_key),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> MailAccountItem:
    async def _create_with_encrypted_password() -> MailAccountItem:
        created = await service.create_mail_account(actor, request)
        if created.password is not None:
            return created.model_copy(update={"password": encrypt_key(created.password).decode("ascii")})
        return created

    cached = await run_idempotent(
        scope="console-mail-create",
        actor_id=actor.id,
        key=idempotency_key,
        response_model=MailAccountItem,
        action=_create_with_encrypted_password,
    )
    plain_item = (
        cached.model_copy(update={"password": decrypt_key(cached.password.encode("ascii"))})
        if cached.password is not None
        else cached
    )
    return _seal_mail_password(plain_item, client_pubkey)


@router.post("/mail-accounts/update", response_model=MailAccountItem, summary="更新发信邮箱配置")
async def update_mail_account(
    request: UpdateMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> MailAccountItem:
    return _seal_mail_password(await service.update_mail_account(actor, request), client_pubkey)


@router.post("/mail-accounts/toggle", response_model=MailAccountItem, summary="启用或停用发信邮箱")
async def toggle_mail_account(
    request: ToggleMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> MailAccountItem:
    return _seal_mail_password(await service.toggle_mail_account(actor, request), client_pubkey)


@router.post("/mail-accounts/delete", response_model=OkResponse, summary="删除发信邮箱")
async def delete_mail_account(
    request: DeleteMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
) -> OkResponse:
    await service.delete_mail_account(actor, request)
    return OkResponse()


@router.post("/mail-accounts/test", response_model=MailAccountItem, summary="使用指定发信邮箱发送测试邮件")
async def test_mail_account(
    request: TestMailAccountRequest,
    actor: User = Depends(require_permission("console:mail:write")),
    service: ConsoleService = Depends(get_console_service),
    client_pubkey: str | None = Header(default=None, alias=CLIENT_PUBKEY_HEADER),
) -> MailAccountItem:
    return _seal_mail_password(await service.test_mail_account(actor, request), client_pubkey)
