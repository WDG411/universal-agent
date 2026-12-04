# 封装业务数据库的异步连接与会话。普通 HTTP、后台操作与 SSE 前置校验各自使用适当生命周期。

from collections.abc import AsyncGenerator  # 引入 AsyncGenerator，供下文使用。
from contextlib import asynccontextmanager  # 将异步生成器用作资源上下文。

from sqlalchemy import text  # 引入 text，供下文使用。
from sqlalchemy.ext.asyncio import (  # 从 sqlalchemy.ext.asyncio 引入下面这组依赖。
    AsyncEngine,  # 补全当前多行表达式的组成项。
    AsyncSession,  # 补全当前多行表达式的组成项。
    async_sessionmaker,  # 补全当前多行表达式的组成项。
    create_async_engine,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。

engine: AsyncEngine = create_async_engine(  # 为异步数据库引擎组装 async_engine。
    settings.db.url,  # 使用应用配置作为当前表达式的输入。
    echo=settings.db.echo,  # 为调用传入 echo。
    pool_size=settings.db.pool_size,  # 为调用传入 pool_size。
    max_overflow=settings.db.max_overflow,  # 为调用传入 max_overflow。
    pool_timeout=settings.db.pool_timeout,  # 为调用传入 pool_timeout。
    pool_recycle=settings.db.pool_recycle,  # 为调用传入 pool_recycle。
    pool_pre_ping=True,  # 取用连接时检查其可用性，丢弃已经断开的连接。
)  # 结束 create_async_engine 的参数列表。

AsyncSessionFactory = async_sessionmaker(  # async_sessionmaker 的结果，结果存入AsyncSessionFactory。
    bind=engine,  # 为调用传入 bind。
    autoflush=False,  # 由仓储和服务明确选择刷新写入的时机。
    expire_on_commit=False,  # 保留提交前已加载的数据，避免响应序列化时触发隐式查询。
)  # 结束 async_sessionmaker 的参数列表。


# 在单个 HTTP 请求内复用会话，结束后及时归还数据库连接。
async def get_session() -> AsyncGenerator[AsyncSession, None]:  # 在单个 HTTP 请求内复用会话，结束后及时归还数据库连接。
    """FastAPI 依赖注入：为单个 HTTP 请求分配并自动关闭独立 AsyncSession"""
    async with AsyncSessionFactory() as session:  # 在受控上下文中创建 AsyncSessionFactory 实例，退出时自动清理。
        yield session  # 把本次打开的异步会话交给调用方。


# 短事务可以由服务或 Worker 自行创建，避免流式请求长期占用业务连接。
@asynccontextmanager  # 将异步生成器用作资源上下文。
async def open_session() -> AsyncGenerator[AsyncSession, None]:  # 打开独立的短生命周期会话。
    """后台任务专用短会话上下文：供仓储层在脱离请求生命周期时安全执行独立事务"""
    async with AsyncSessionFactory() as session:  # 在受控上下文中创建 AsyncSessionFactory 实例，退出时自动清理。
        yield session  # 把本次打开的异步会话交给调用方。


# 只读检查 Docker 已经准备好运行所需的表。
async def check_database() -> None:  # 只读检查 Docker 已经准备好运行所需的表。
    """在接受请求前验证数据库连接和初始化结构。"""
    async with engine.connect() as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
        # 等待scalars 的结果，结果存入result。
        result = await connection.scalars(text(
            "\n"  # 保留 SQL 文本边界。
            "            SELECT name FROM (VALUES\n"  # 从表名清单选择需要回报的关系。
            "                ('identity.users'), ('identity.roles'), ('identity.permissions'), ('identity.role_permissions'), ('identity.user_roles'), ('identity.sessions'), ('identity.refresh_tokens'),\n"  # 检查鉴权和刷新凭证表。
            "                ('identity.voice_profiles'),\n"
            "                ('conversation.threads'), ('conversation.run_attempts'),\n"  # 确保账户、会话及执行尝试表已经存在。
            "                ('knowledge.bases'), ('knowledge.documents'), ('knowledge.ingestion_jobs'),\n"  # 确认知识库、上传文件及入库队列表已经创建。
            "                ('knowledge.parent_chunks'), ('knowledge.user_settings'), ('model_catalog.platforms'), ('model_catalog.models'),\n"  # 确认父块、模型平台与模型明细表已经创建。
            "                ('model_catalog.role_bindings'), ('model_catalog.revision'), ('system.settings'), ('system.announcements'),\n"  # 确认默认职责和目录版本表已经创建。
            "                ('checkpoint.checkpoints'), ('checkpoint.checkpoint_blobs'), ('checkpoint.checkpoint_writes')\n"  # 确认 LangGraph Saver 使用的三个持久化表已经创建。
            "            ) AS required(name) WHERE to_regclass(name) IS NULL\n"  # 只返回 PostgreSQL 找不到的表名，从而区分完整初始化和空库。
            "        "))  # 附加这行文字到当前模板或固定值。
        if missing := result.all():  # 仅当条件成立时执行：取得all 的结果并暂存。
            raise RuntimeError(f"PostgreSQL 尚未由 Docker 初始化，缺少表：{', '.join(missing)}")  # 抛出创建 RuntimeError 实例，交由上层处理。
        scoped = await connection.scalar(text(
            "SELECT EXISTS (SELECT 1 FROM information_schema.columns "
            "WHERE table_schema = 'model_catalog' AND table_name = 'revision' AND column_name = 'user_id')"
        ))
        if not scoped:
            raise RuntimeError("当前 PostgreSQL 使用共享模型目录结构，请使用初始化 SQL 创建新数据库")
    logger.info("PostgreSQL 业务数据库连接池就绪")  # 记录关键运行进展。


# 关闭业务连接池，释放空闲连接和事件循环资源。
async def close_database() -> None:  # 关闭业务连接池，释放空闲连接和事件循环资源。
    """应用关闭时释放数据库连接池"""
    await engine.dispose()  # 等待dispose 的结果完成。
    logger.info("PostgreSQL 业务数据库连接池已关闭")  # 记录关键运行进展。
