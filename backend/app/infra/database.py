from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager

from sqlalchemy import text
from sqlalchemy.ext.asyncio import (
    AsyncEngine,
    AsyncSession,
    async_sessionmaker,
    create_async_engine,
)

from app.core.config import settings
from app.core.logging import get_logger

logger = get_logger(__name__)

engine: AsyncEngine = create_async_engine(
    settings.db.url,
    echo=settings.db.echo,
    pool_size=settings.db.pool_size,
    max_overflow=settings.db.max_overflow,
    pool_timeout=settings.db.pool_timeout,
    pool_recycle=settings.db.pool_recycle,
    pool_pre_ping=True,
    connect_args={
        "server_settings": {
            "search_path": f"{settings.db.biz_schema},public",
        }
    },
)

AsyncSessionFactory = async_sessionmaker(
    bind=engine,
    autoflush=False,
    expire_on_commit=False,
)


async def get_session() -> AsyncGenerator[AsyncSession, None]:
    """FastAPI 依赖注入：为单个 HTTP 请求分配并自动关闭独立 AsyncSession"""
    async with AsyncSessionFactory() as session:
        yield session


@asynccontextmanager
async def open_session() -> AsyncGenerator[AsyncSession, None]:
    """后台任务专用短会话上下文：供仓储层在脱离请求生命周期时安全执行独立事务"""
    async with AsyncSessionFactory() as session:
        yield session


async def check_database() -> None:
    """应用启动时的数据库连通性自检"""
    async with engine.connect() as connection:
        await connection.execute(text("SELECT 1"))
    logger.info("PostgreSQL 业务数据库连接池就绪", schema=settings.db.biz_schema)


async def close_database() -> None:
    """应用关闭时释放数据库连接池"""
    await engine.dispose()
    logger.info("PostgreSQL 业务数据库连接池已关闭")
