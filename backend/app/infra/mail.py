# 邮箱发信池调度器与 Redis 邮箱验证码服务：按优先级与轮询从 system.mail_accounts 发信，失败自动切换下一个可用账号。

from __future__ import annotations

from datetime import datetime, timezone
from email.header import Header
from email.mime.text import MIMEText
from email.utils import formataddr
from hashlib import sha256
import hmac
import re
import secrets
import smtplib
import ssl

from anyio import to_thread
from redis.exceptions import RedisError
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import settings
from app.core.crypto import decrypt_key
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.core.outbound_guard import validate_outbound_host, validate_outbound_host_async
from app.infra.analytics import record_metric
from app.infra.redis import cache_delete, console_mail_accounts_key, get_redis
from app.infra.system_models import SystemMailAccount

logger = get_logger(__name__)

EMAIL_REGEX = re.compile(r"^[^@\s]+@[^@\s]+\.[^@\s]+$")
EMAIL_CODE_TTL_SECONDS = 300
EMAIL_CODE_COOLDOWN_SECONDS = 60
EMAIL_CODE_MAX_ATTEMPTS = 5
SMTP_TIMEOUT_SECONDS = 15


def normalize_email(raw_email: str) -> str:
    email = raw_email.strip().lower()
    if len(email) > 255 or not EMAIL_REGEX.match(email):
        raise ApplicationError("邮箱格式不正确", code="INVALID_EMAIL", status_code=422)
    return email


def _email_digest(email: str) -> str:
    return sha256(email.encode("utf-8")).hexdigest()


def _code_key(purpose: str, email: str) -> str:
    return f"{settings.redis.key_prefix}:email_code:{purpose}:{_email_digest(email)}"


def _cooldown_key(purpose: str, email: str) -> str:
    return f"{settings.redis.key_prefix}:email_cooldown:{purpose}:{_email_digest(email)}"


def _attempts_key(purpose: str, email: str) -> str:
    return f"{settings.redis.key_prefix}:email_attempts:{purpose}:{_email_digest(email)}"


def generate_email_code() -> str:
    return f"{secrets.randbelow(1_000_000):06d}"


async def acquire_email_code_cooldown(email: str, *, purpose: str = "register") -> None:
    """使用原子 SET NX EX 抢占发信冷却锁，杜绝并发请求绕过冷却重复触发 SMTP。"""
    key = _cooldown_key(purpose, email)
    try:
        client = get_redis()
        acquired = await client.set(key, "1", nx=True, ex=EMAIL_CODE_COOLDOWN_SECONDS)
        if not acquired:
            ttl = await client.ttl(key)
            wait_seconds = ttl if (ttl and ttl > 0) else EMAIL_CODE_COOLDOWN_SECONDS
            raise ApplicationError(
                f"发送过于频繁，请在 {wait_seconds} 秒后重试",
                code="EMAIL_CODE_COOLDOWN",
                status_code=429,
            )
    except RedisError as exc:
        raise ApplicationError("验证码服务暂不可用", code="EMAIL_CODE_UNAVAILABLE", status_code=503) from exc


async def release_email_code_cooldown(email: str, *, purpose: str = "register") -> None:
    """SMTP 发送失败时回滚冷却锁，避免因上游瞬时故障锁死用户重试。"""
    try:
        await get_redis().delete(_cooldown_key(purpose, email))
    except RedisError:
        pass


async def ensure_email_code_not_in_cooldown(email: str, *, purpose: str = "register") -> None:
    await acquire_email_code_cooldown(email, purpose=purpose)


async def store_email_code(email: str, code: str, *, purpose: str = "register") -> None:
    try:
        client = get_redis()
        pipe = client.pipeline()
        pipe.set(_code_key(purpose, email), code, ex=EMAIL_CODE_TTL_SECONDS)
        pipe.delete(_attempts_key(purpose, email))
        pipe.set(_cooldown_key(purpose, email), "1", ex=EMAIL_CODE_COOLDOWN_SECONDS)
        await pipe.execute()
    except RedisError as exc:
        raise ApplicationError("验证码服务暂不可用", code="EMAIL_CODE_UNAVAILABLE", status_code=503) from exc


async def verify_and_consume_email_code(email: str, code: str, *, purpose: str = "register") -> None:
    ckey = _code_key(purpose, email)
    akey = _attempts_key(purpose, email)
    try:
        client = get_redis()
        stored = await client.get(ckey)
        if not stored:
            raise ApplicationError("邮箱验证码已过期或不存在，请重新获取", code="INVALID_EMAIL_CODE", status_code=400)
        if not hmac.compare_digest(stored, code.strip()):
            attempts = await client.incr(akey)
            await client.expire(akey, EMAIL_CODE_TTL_SECONDS)
            if attempts >= EMAIL_CODE_MAX_ATTEMPTS:
                await client.delete(ckey, akey)
                raise ApplicationError("验证码错误次数过多，请重新获取", code="INVALID_EMAIL_CODE", status_code=400)
            raise ApplicationError("邮箱验证码不正确", code="INVALID_EMAIL_CODE", status_code=400)
        await client.delete(ckey, akey)
    except RedisError as exc:
        raise ApplicationError("验证码服务暂不可用", code="EMAIL_CODE_UNAVAILABLE", status_code=503) from exc


async def validate_smtp_host(host: str, port: int) -> None:
    """校验 SMTP 主机名及其 DNS 解析结果均为合法公网目标，阻断内网/元数据 SSRF。"""
    try:
        await validate_outbound_host_async(host, port)
    except (ValueError, OSError) as exc:
        raise ApplicationError(
            f"SMTP 主机地址不合法或被安全策略拦截：{exc}",
            code="INVALID_SMTP_HOST",
            status_code=422,
        ) from exc


def _send_smtp_sync(
    *,
    host: str,
    port: int,
    use_tls: bool,
    username: str,
    password: str,
    from_email: str,
    from_name: str,
    to_email: str,
    subject: str,
    body_text: str,
) -> None:
    # 连接前再次执行 DNS + IP 安全校验，配合默认 TLS 上下文校验服务器证书链与主机名。
    validate_outbound_host(host, port)
    tls_context = ssl.create_default_context()

    msg = MIMEText(body_text, "plain", "utf-8")
    msg["Subject"] = str(Header(subject, "utf-8"))
    msg["From"] = formataddr((str(Header(from_name, "utf-8")), from_email))
    msg["To"] = to_email

    if port == 465:
        with smtplib.SMTP_SSL(host, port, timeout=SMTP_TIMEOUT_SECONDS, context=tls_context) as smtp:
            smtp.login(username, password)
            smtp.sendmail(from_email, [to_email], msg.as_string())
        return

    with smtplib.SMTP(host, port, timeout=SMTP_TIMEOUT_SECONDS) as smtp:
        smtp.ehlo()
        if use_tls:
            smtp.starttls(context=tls_context)
            smtp.ehlo()
        smtp.login(username, password)
        smtp.sendmail(from_email, [to_email], msg.as_string())


async def send_mail_via_account(
    account: SystemMailAccount,
    *,
    to_email: str,
    subject: str,
    body_text: str,
) -> None:
    password = decrypt_key(account.password_ciphertext)
    await to_thread.run_sync(
        lambda: _send_smtp_sync(
            host=account.smtp_host,
            port=account.smtp_port,
            use_tls=account.use_tls,
            username=account.username,
            password=password,
            from_email=account.from_email,
            from_name=account.from_name,
            to_email=to_email,
            subject=subject,
            body_text=body_text,
        ),
    )


async def dispatch_mail_from_pool(
    session: AsyncSession,
    *,
    to_email: str,
    subject: str,
    body_text: str,
) -> str:
    """从 system.mail_accounts 启用池中按优先级与最近使用时间依次发信，失败自动故障转移。"""
    accounts = list(
        (
            await session.scalars(
                select(SystemMailAccount)
                .where(SystemMailAccount.enabled.is_(True))
                .order_by(
                    SystemMailAccount.priority.asc(),
                    SystemMailAccount.last_used_at.asc().nullsfirst(),
                    SystemMailAccount.created_at.asc(),
                )
            )
        ).all()
    )
    if not accounts:
        raise ApplicationError(
            "尚未配置可用的发信邮箱，请联系管理员在控制台「邮箱管理」中添加并启用发信邮箱",
            code="MAIL_POOL_EMPTY",
            status_code=503,
        )

    last_exc: Exception | None = None
    for account in accounts:
        try:
            await send_mail_via_account(account, to_email=to_email, subject=subject, body_text=body_text)
            account.last_used_at = datetime.now(timezone.utc)
            account.last_error = None
            account.updated_at = account.last_used_at
            await session.commit()
            await cache_delete(console_mail_accounts_key())
            await record_metric("mail_sent")
            logger.info("邮件发送成功", mail_account=account.name, to_email=to_email)
            return account.name
        except Exception as exc:
            last_exc = exc
            err_text = str(exc).strip()[:500] or exc.__class__.__name__
            account.last_error = err_text
            account.updated_at = datetime.now(timezone.utc)
            await session.commit()
            await cache_delete(console_mail_accounts_key())
            await record_metric("mail_failed")
            logger.warning("发信邮箱发送失败，尝试切换下一个", mail_account=account.name, error=err_text)

    raise ApplicationError(
        "邮件发送失败，所有可用发信邮箱均未送达，请稍后重试或检查控制台邮箱配置",
        code="MAIL_DELIVERY_FAILED",
        status_code=503,
    ) from last_exc
