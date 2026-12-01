# 以用户名或用户 ID 取得账户记录，并封装新用户写入事务。

from sqlalchemy import select
from sqlalchemy.exc import IntegrityError
from sqlalchemy.ext.asyncio import AsyncSession

from .exceptions import UsernameAlreadyExistsError
from .models import User


class AuthRepository:
    """用户表数据访问层（操作 biz.users）"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    # 按已标准化用户名查询，用于登录和注册查重。
    async def get_by_username(self, username: str) -> User | None:
        stmt = select(User).where(User.username == username)
        result = await self.session.execute(stmt)
        return result.scalar_one_or_none()

    # 鉴权依赖用令牌中的用户 ID 确认账号仍存在。
    async def get_by_id(self, user_id: int) -> User | None:
        stmt = select(User).where(User.id == user_id)
        result = await self.session.execute(stmt)
        return result.scalar_one_or_none()

    # 持久化哈希而非明文，提交后取得数据库生成的用户字段。
    async def create_user(self, username: str, password_hash: str) -> User:
        """写入新用户记录；并发触发唯一约束冲突时回滚并抛出 409"""
        user = User(username=username, password_hash=password_hash)
        self.session.add(user)
        try:
            await self.session.commit()
        except IntegrityError as exc:
            await self.session.rollback()
            raise UsernameAlreadyExistsError() from exc
        await self.session.refresh(user)
        return user
