# 以用户名或用户 ID 取得账户记录，并封装新用户写入事务。

from sqlalchemy import select, text  # 构建数据库查询。

from app.core.config import settings  # 引入 settings，供下文使用。
from sqlalchemy.exc import IntegrityError  # 引入 IntegrityError，供下文使用。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from .exceptions import UsernameAlreadyExistsError  # 引入 UsernameAlreadyExistsError，供下文使用。
from .models import User  # 引入 User，供下文使用。


class AuthRepository:  # 定义 AuthRepository 的数据结构与行为。
    """用户表数据访问层（操作 identity.users）"""

    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.session = session  # 设置self.session。

    # 按已标准化用户名查询，用于登录和注册查重。
    async def get_by_username(self, username: str) -> User | None:  # 按已标准化用户名查询，用于登录和注册查重。
        stmt = select(User).where(User.username == username)  # where 的结果，结果存入stmt。
        result = await self.session.execute(stmt)  # 等待execute 的结果，结果存入result。
        return result.scalar_one_or_none()  # 返回scalar_one_or_none 的结果。

    # 鉴权依赖用令牌中的用户 ID 确认账号仍存在。
    async def get_by_id(self, user_id: int) -> User | None:  # 鉴权依赖用令牌中的用户 ID 确认账号仍存在。
        stmt = select(User).where(User.id == user_id)  # where 的结果，结果存入stmt。
        result = await self.session.execute(stmt)  # 等待execute 的结果，结果存入result。
        return result.scalar_one_or_none()  # 返回scalar_one_or_none 的结果。

    # 持久化哈希而非明文，提交后取得数据库生成的用户字段。
    async def create_user(self, username: str, password_hash: str) -> User:  # 持久化哈希而非明文，提交后取得数据库生成的用户字段。
        """写入新用户记录；并发触发唯一约束冲突时回滚并抛出 409"""
        local_setup = settings.app.debug and settings.app.host in {"127.0.0.1", "::1", "localhost"}  # 设置local_setup。
        first_admin = False  # 设置first_admin。
        if local_setup:  # 仅当条件成立时执行：local_setup。
            # 锁住首位账号的判定，避免并发注册都变成管理员。
            await self.session.execute(text("SELECT pg_advisory_xact_lock(46391212)"))  # 等待execute 的结果完成。
            first_admin = await self.session.scalar(select(User.id).limit(1)) is None  # 设置first_admin。
        user = User(username=username, password_hash=password_hash, is_admin=first_admin)  # 创建 User 实例，结果存入user。
        self.session.add(user)  # 把当前对象纳入会话或集合。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            await self.session.commit()  # 等待提交事务并持久化操作完成。
        except IntegrityError as exc:  # 捕获IntegrityError并进入恢复或响应处理。
            await self.session.rollback()  # 等待回滚当前事务完成。
            raise UsernameAlreadyExistsError() from exc  # 抛出创建 UsernameAlreadyExistsError 实例，交由上层处理。
        await self.session.refresh(user)  # 等待refresh 的结果完成。
        return user  # 返回user。
