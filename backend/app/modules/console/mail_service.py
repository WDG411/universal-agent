# 控制台发信邮箱池子域服务：SMTP 凭据加密 CRUD、启停控制与连通性测试。

from datetime import datetime, timezone

from app.core.exceptions import ApplicationError, NotFoundError
from app.core.logging import get_logger
from app.infra.mail import normalize_email, send_mail_via_account
from app.modules.auth.models import User
from app.modules.models.credentials import decrypt_key, encrypt_key

from .models import SystemMailAccount
from .repository import ConsoleRepository
from .schemas import (
    CreateMailAccountRequest,
    DeleteMailAccountRequest,
    MailAccountItem,
    TestMailAccountRequest,
    ToggleMailAccountRequest,
    UpdateMailAccountRequest,
)

logger = get_logger(__name__)


def _to_mail_item(record: SystemMailAccount) -> MailAccountItem:
    item = MailAccountItem.model_validate(record)
    decrypted: str | None = None
    if record.password_ciphertext:
        try:
            decrypted = decrypt_key(record.password_ciphertext)
        except Exception:
            decrypted = None
    return item.model_copy(update={"password": decrypted})


class ConsoleMailService:
    """封装系统发信邮箱池管理用例。"""

    def __init__(self, repo: ConsoleRepository) -> None:
        self.repo = repo

    async def list_mail_accounts(self) -> list[MailAccountItem]:
        rows = await self.repo.list_mail_accounts()
        return [_to_mail_item(row) for row in rows]

    async def create_mail_account(self, actor: User, request: CreateMailAccountRequest) -> MailAccountItem:
        from_email = normalize_email(request.from_email)
        ciphertext = encrypt_key(request.password)
        record = await self.repo.create_mail_account(
            name=request.name,
            smtp_host=request.smtp_host,
            smtp_port=request.smtp_port,
            use_tls=request.use_tls,
            username=request.username,
            password_ciphertext=ciphertext,
            from_email=from_email,
            from_name=request.from_name,
            enabled=request.enabled,
            priority=request.priority,
        )
        logger.info("管理员新增发信邮箱", actor_id=actor.id, mail_account_id=str(record.id), from_email=from_email)
        return _to_mail_item(record)

    async def update_mail_account(self, actor: User, request: UpdateMailAccountRequest) -> MailAccountItem:
        record = await self.repo.get_mail_account(request.id)
        if record is None:
            raise NotFoundError("发信邮箱不存在", code="MAIL_ACCOUNT_NOT_FOUND")
        from_email = normalize_email(request.from_email)
        ciphertext = encrypt_key(request.password) if request.password else None
        updated = await self.repo.update_mail_account(
            record,
            name=request.name,
            smtp_host=request.smtp_host,
            smtp_port=request.smtp_port,
            use_tls=request.use_tls,
            username=request.username,
            password_ciphertext=ciphertext,
            from_email=from_email,
            from_name=request.from_name,
            enabled=request.enabled,
            priority=request.priority,
        )
        logger.info("管理员更新发信邮箱", actor_id=actor.id, mail_account_id=str(updated.id))
        return _to_mail_item(updated)

    async def toggle_mail_account(self, actor: User, request: ToggleMailAccountRequest) -> MailAccountItem:
        record = await self.repo.get_mail_account(request.id)
        if record is None:
            raise NotFoundError("发信邮箱不存在", code="MAIL_ACCOUNT_NOT_FOUND")
        updated = await self.repo.toggle_mail_account(record, request.enabled)
        logger.info("管理员切换发信邮箱状态", actor_id=actor.id, mail_account_id=str(updated.id), enabled=updated.enabled)
        return _to_mail_item(updated)

    async def delete_mail_account(self, actor: User, request: DeleteMailAccountRequest) -> None:
        record = await self.repo.get_mail_account(request.id)
        if record is None:
            raise NotFoundError("发信邮箱不存在", code="MAIL_ACCOUNT_NOT_FOUND")
        await self.repo.delete_mail_account(record)
        logger.info("管理员删除发信邮箱", actor_id=actor.id, mail_account_id=str(request.id))

    async def test_mail_account(self, actor: User, request: TestMailAccountRequest) -> MailAccountItem:
        record = await self.repo.get_mail_account(request.id)
        if record is None:
            raise NotFoundError("发信邮箱不存在", code="MAIL_ACCOUNT_NOT_FOUND")
        to_email = normalize_email(request.to_email)
        now = datetime.now(timezone.utc)
        try:
            await send_mail_via_account(
                record,
                to_email=to_email,
                subject="Universal Agent 发信邮箱连通性测试",
                body_text=(
                    f"这是一封来自 Universal Agent 控制台「{record.name}」的测试邮件。\n\n"
                    f"如果您收到此邮件，说明该 SMTP 发信账号配置正常，可用于发送注册验证码。"
                ),
            )
            record.last_used_at = now
            record.last_error = None
            record.updated_at = now
            await self.repo.session.commit()
            await self.repo.session.refresh(record)
            logger.info("发信邮箱测试成功", actor_id=actor.id, mail_account_id=str(record.id), to_email=to_email)
            return _to_mail_item(record)
        except Exception as exc:
            err_text = str(exc).strip()[:500] or exc.__class__.__name__
            record.last_error = err_text
            record.updated_at = now
            await self.repo.session.commit()
            logger.warning("发信邮箱测试失败", actor_id=actor.id, mail_account_id=str(record.id), error=err_text)
            raise ApplicationError(
                f"测试邮件发送失败：{err_text}",
                code="MAIL_TEST_FAILED",
                status_code=502,
            ) from exc
