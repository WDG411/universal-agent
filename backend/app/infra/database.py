# 封装业务数据库的异步连接与会话。普通 HTTP、后台操作与 SSE 前置校验各自使用适当生命周期。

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


# 在单个 HTTP 请求内复用会话，结束后及时归还数据库连接。
async def get_session() -> AsyncGenerator[AsyncSession, None]:
    """FastAPI 依赖注入：为单个 HTTP 请求分配并自动关闭独立 AsyncSession"""
    async with AsyncSessionFactory() as session:
        yield session


# 短事务可以由服务或 Worker 自行创建，避免流式请求长期占用业务连接。
@asynccontextmanager
async def open_session() -> AsyncGenerator[AsyncSession, None]:
    """后台任务专用短会话上下文：供仓储层在脱离请求生命周期时安全执行独立事务"""
    async with AsyncSessionFactory() as session:
        yield session


# 执行轻量查询验证数据库连通性，启动阶段即可发现连接配置问题。
async def check_database() -> None:
    """应用启动时的数据库连通性自检"""
    async with engine.connect() as connection:
        await connection.execute(text("SELECT 1"))
    logger.info("PostgreSQL 业务数据库连接池就绪", schema=settings.db.biz_schema)


# 关闭业务连接池，释放空闲连接和事件循环资源。
async def close_database() -> None:
    """应用关闭时释放数据库连接池"""
    await engine.dispose()
    logger.info("PostgreSQL 业务数据库连接池已关闭")
