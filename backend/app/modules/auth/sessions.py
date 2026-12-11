# 登录、刷新和撤销共享 PostgreSQL 事务。Redis 中保存可重建的授权快照。

from dataclasses import dataclass  # 类型化鉴权和签发结果。
from datetime import datetime, timedelta, timezone  # 记录会话及轮换时间。
from hashlib import sha256  # 仅存储刷新令牌摘要。
import ipaddress
from secrets import token_urlsafe  # 生成随机刷新令牌。
from uuid import UUID, uuid4  # 独立标识每个登录设备。

from sqlalchemy import delete, func, or_, select, text  # 使用短事务查询与通知。
from sqlalchemy.ext.asyncio import AsyncSession  # 复用请求事务。

from app.core.config import settings  # 读取 JWT 和刷新有效期。
from app.core.exceptions import UnauthorizedError  # 规范化会话鉴权失败。
from app.core.logging import get_logger
from app.infra.database import open_session
from app.core.security import create_access_token  # 签发带 sid 的 JWT。
from app.infra.redis import cache_session, session_cache  # 同步缓存和持久状态。

from .models import LoginSession, RefreshCredential, User
from .repository import load_user_access
from .schemas import LoginResponse, UserInfo  # 只投影公开响应。

REVOCATION_CHANNEL = "auth_session_revoked"  # 随撤销事务提交通知所有 API 进程。
logger = get_logger(__name__)


def _normalize_ip(raw: str | None) -> str | None:
    if not raw:
        return None
    candidate = raw.split(",", 1)[0].strip()
    if not candidate:
        return None
    try:
        return str(ipaddress.ip_address(candidate))
    except ValueError:
        return None


def _normalize_user_agent(raw: str | None) -> str | None:
    if not raw:
        return None
    trimmed = raw.strip()
    return trimmed[:512] if trimmed else None


@dataclass(frozen=True, slots=True)  # SSE 无需持有账号 ORM 实例。
class AccessIdentity:  # 已解析的访问身份。
    user_id: int  # 账户标识。
    sid: UUID  # 当前登录会话标识。


@dataclass(frozen=True, slots=True)  # 将刷新凭证留在 Auth 路由边界内。
class IssuedSession:  # 登录或刷新成功结果。
    response: LoginResponse  # 只包含对外可见的 JWT 与用户资料。
    refresh_token: str  # 交给服务端设置 HttpOnly Cookie。
    expires_at: datetime  # 按绝对有效期设置 Cookie 寿命。


def _digest(raw: str) -> bytes:  # 刷新令牌随机且高熵。
    return sha256(raw.encode()).digest()  # 保留固定长度摘要供查询。


async def authorized_user(db: AsyncSession, identity: AccessIdentity) -> User | None:  # 联合验证账户和会话。
    cached = await session_cache(identity.sid)  # 先检查撤销缓存。
    if cached == "revoked":  # 所有处于同一会话的访问令牌一并失效。
        return None  # 无需继续读数据库。
    user = await db.scalar(  # 合并会话检查与接口已经需要的账户查询。
        select(User).join(LoginSession, LoginSession.user_id == User.id).where(  # 账号与 sid 必须匹配。
            User.id == identity.user_id, User.status == "active",  # 禁用账号无法访问。
            LoginSession.id == identity.sid, LoginSession.revoked_at.is_(None),  # 检查撤销以防缓存不同步。
            LoginSession.expires_at > func.now(),  # 校验会话绝对期限。
        )  # 完成授权筛选。
    )  # PostgreSQL 始终裁决有效身份。
    if user is not None:
        await load_user_access(db, user)
        if cached is None:
            await cache_session(identity.sid, revoked=False)
    return user


class AuthSessions:  # 管理独立认证命令的事务。
    def __init__(self, db: AsyncSession) -> None:  # 使用调用方提供的短会话。
        self.db = db  # 请求结束时由依赖释放。

    async def create(
        self,
        user: User,
        *,
        ip_address: str | None = None,
        user_agent: str | None = None,
    ) -> IssuedSession:  # 口令验证通过后建立设备会话。
        now = datetime.now(timezone.utc)
        expires = now + timedelta(days=settings.jwt.refresh_days)  # 约束累积轮换期限。
        user.last_login_at = now
        state = LoginSession(
            id=uuid4(),
            user_id=user.id,
            ip_address=_normalize_ip(ip_address),
            user_agent=_normalize_user_agent(user_agent),
            last_seen_at=now,
            expires_at=expires,
        )  # 分配可独立撤销的 sid。
        self.db.add(state)  # 同一次登录只生成一个家族。
        await self.db.flush()  # 先写父会话，再写关联的刷新记录。
        return await self._issue(user, state)  # 一次提交签发。

    async def rotate(
        self,
        raw: str | None,
        *,
        ip_address: str | None = None,
        user_agent: str | None = None,
    ) -> IssuedSession:  # 原子消耗旧凭证并创建新凭证。
        state, credential = await self._lock(raw)  # 按家族行锁顺序处理并发刷新。
        now = datetime.now(timezone.utc)  # 读取用于签发与撤销的时刻。
        if state.revoked_at is not None or state.expires_at <= now:  # 已失效会话禁止继续轮换。
            raise UnauthorizedError("会话已失效，请重新登录", code="SESSION_REVOKED")  # 前端退出当前会话。
        if credential.used_at is not None:  # 刷新凭证已经成功使用过。
            await self._revoke(state)  # 立即撤销该家族及已签发的 JWT。
            raise UnauthorizedError("刷新令牌重放，会话已撤销", code="REFRESH_REUSED")  # 禁止重复获取访问权。
        user = await self.db.get(User, state.user_id)  # 取得登录账户。
        if user is None or user.status != "active":  # 禁用或删除后禁止刷新。
            raise UnauthorizedError("账号不可用")  # 映射为统一 401。
        credential.used_at = now  # 与新令牌在同一事务更新。
        state.last_seen_at = now
        normalized_ip = _normalize_ip(ip_address)
        if normalized_ip is not None:
            state.ip_address = normalized_ip
        normalized_ua = _normalize_user_agent(user_agent)
        if normalized_ua is not None:
            state.user_agent = normalized_ua
        return await self._issue(user, state)  # 交给路由设置新 Cookie。

    async def logout(self, raw: str | None) -> None:  # 用刷新 Cookie 定位待撤销的登录会话。
        try:  # 支持重复登出或没有 Cookie 的清理。
            state, _ = await self._lock(raw)  # 包含已使用的旧凭证所属家族。
        except UnauthorizedError:  # 无合法凭证时无需撤销数据库会话。
            return  # 路由仍移除 Cookie。
        if state.revoked_at is None:  # 仅首次撤销需要通知。
            await self._revoke(state)  # 持久化并唤醒 SSE。

    async def _lock(self, raw: str | None) -> tuple[LoginSession, RefreshCredential]:  # 先锁家族再读取轮换记录。
        if not raw or len(raw) > 128:  # 只允许正常范围内的随机令牌。
            raise UnauthorizedError("缺少有效的刷新会话", code="INVALID_REFRESH_TOKEN")  # 不执行签发。
        key = _digest(raw)  # 数据库不接收明文。
        sid = await self.db.scalar(select(RefreshCredential.session_id).where(RefreshCredential.token_hash == key))  # 找到家族。
        state = await self.db.get(LoginSession, sid, with_for_update=True) if sid else None  # 序列化同一家族并发请求。
        credential = await self.db.get(RefreshCredential, key) if state else None  # 锁后读取最新 used_at。
        if state is None or credential is None:  # 持久会话不存在或令牌无法匹配。
            raise UnauthorizedError("刷新令牌无效", code="INVALID_REFRESH_TOKEN")  # 返回一致的认证失败。
        return state, credential  # 由调用者更新并提交。

    async def _issue(self, user: User, state: LoginSession) -> IssuedSession:  # 落库之后再发放凭证。
        refresh = token_urlsafe(48)  # 随机生成新令牌。
        self.db.add(RefreshCredential(token_hash=_digest(refresh), session_id=state.id))  # 仅保存令牌摘要。
        await self.db.commit()
        await load_user_access(self.db, user)
        await cache_session(state.id, revoked=False)
        response = LoginResponse(
            access_token=create_access_token(user.id, user.username, state.id),  # 签发短期 JWT。
            user=UserInfo.model_validate(user),  # 隐藏账号私密字段。
        )  # 完成登录响应。
        return IssuedSession(response, refresh, state.expires_at)  # 只向路由交付刷新明文。

    async def _revoke(self, state: LoginSession) -> None:  # 将撤销与跨进程通知绑定到同一个事务。
        state.revoked_at = datetime.now(timezone.utc)  # 记录实际撤销时间。
        await self.db.execute(  # NOTIFY 在提交后可见。
            text("SELECT pg_notify(:channel, :sid)"), {"channel": REVOCATION_CHANNEL, "sid": str(state.id)},  # 只广播 sid。
        )  # 结束通知注册。
        await self.db.commit()  # 先完成权威撤销。
        await cache_session(state.id, revoked=True)  # 覆盖 Redis 有效快照。


async def cleanup_expired_sessions(
    *,
    revoked_retention: timedelta = timedelta(days=7),
    batch_size: int = 500,
) -> tuple[int, int]:
    """分批清理已过期/已撤销登录会话及其关联刷新令牌（逻辑外键模式下由应用层显式级联）。"""
    now = datetime.now(timezone.utc)
    revoked_cutoff = now - revoked_retention
    async with open_session() as session:
        stale_session_ids = list(await session.scalars(
            select(LoginSession.id)
            .where(or_(LoginSession.expires_at <= now, LoginSession.revoked_at <= revoked_cutoff))
            .limit(batch_size)
        ))
        deleted_sessions = 0
        deleted_tokens = 0
        if stale_session_ids:
            deleted_tokens += len((await session.execute(
                delete(RefreshCredential)
                .where(RefreshCredential.session_id.in_(stale_session_ids))
                .returning(RefreshCredential.token_hash)
            )).all())
            deleted_sessions = len((await session.execute(
                delete(LoginSession).where(LoginSession.id.in_(stale_session_ids)).returning(LoginSession.id)
            )).all())

        stale_token_hashes = list(await session.scalars(
            select(RefreshCredential.token_hash)
            .where(RefreshCredential.used_at <= revoked_cutoff)
            .limit(batch_size)
        ))
        if stale_token_hashes:
            deleted_tokens += len((await session.execute(
                delete(RefreshCredential)
                .where(RefreshCredential.token_hash.in_(stale_token_hashes))
                .returning(RefreshCredential.token_hash)
            )).all())

        if deleted_sessions or deleted_tokens:
            await session.commit()
            logger.info("已清理过期认证会话与旧刷新令牌", sessions=deleted_sessions, refresh_tokens=deleted_tokens)
    return deleted_sessions, deleted_tokens
