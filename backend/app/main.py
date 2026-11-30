from contextlib import asynccontextmanager
from contextlib import suppress
import asyncio
import sys
from threading import Event
import time
from uuid import UUID, uuid4

from fastapi import FastAPI, Request
from fastapi.encoders import jsonable_encoder
from fastapi.exceptions import RequestValidationError
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import JSONResponse
import structlog
import uvicorn

from app.agents.registry import init_agent_registry
from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import configure_logging, get_logger
from app.infra.checkpointer import close_checkpointer, init_checkpointer
from app.infra.database import check_database, close_database
from app.infra.llm import DEFAULT_MODELS_YAML, init_model_registry, model_registry
from app.infra.milvus import close_milvus_store, init_milvus_store
from app.modules.auth.router import router as auth_router
from app.modules.chat.router import router as chat_router
from app.modules.chat_thread.router import router as chat_thread_router
from app.modules.knowledge.router import router as knowledge_router
from app.modules.knowledge.ingestion import ensure_ingestion_schema, run_ingestion_worker
from app.modules.knowledge.notifications import KnowledgeNotifications
from app.modules.meta.router import router as meta_router

configure_logging(settings.logging.level)
logger = get_logger(__name__)


@asynccontextmanager
async def lifespan(app: FastAPI):
    """FastAPI 生命周期管理：初始化模型池、数据库、Checkpointer、Milvus 与 AgentRegistry"""
    logger.info("应用启动中", app_name=settings.app.name, host=settings.app.host, port=settings.app.port)

    try:
        llm_registry = init_model_registry(DEFAULT_MODELS_YAML, eager=True)
        await check_database()
        await ensure_ingestion_schema()
        checkpointer = await init_checkpointer()
        init_milvus_store()
        agent_registry = init_agent_registry(checkpointer)

        app.state.checkpointer = checkpointer
        app.state.agent_registry = agent_registry
        app.state.active_threads = set[UUID]()

        logger.info(
            "应用初始化完成",
            loaded_models=llm_registry.list_models(),
            loaded_embeddings=llm_registry.list_embeddings(),
            loaded_rerankers=llm_registry.list_rerankers(),
            agents=[s.agent_id for s in agent_registry.list_specs()],
        )
        stop_ingestion = Event()
        app.state.knowledge_notifications = KnowledgeNotifications()
        listener = asyncio.create_task(app.state.knowledge_notifications.listen())
        ingestion = asyncio.create_task(run_ingestion_worker(stop_ingestion))
        try:
            yield
        finally:
            stop_ingestion.set()
            try:
                await ingestion
            finally:
                listener.cancel()
                with suppress(asyncio.CancelledError):
                    await listener
    finally:
        logger.info("应用关闭中，开始释放基础设施连接")
        await model_registry.aclose()
        close_milvus_store()
        await close_checkpointer()
        await close_database()


app = FastAPI(
    title=settings.app.name,
    debug=settings.app.debug,
    lifespan=lifespan,
)

app.add_middleware(
    CORSMiddleware,
    allow_origins=settings.app.cors_origins,
    allow_credentials=True,
    allow_methods=["GET", "POST", "OPTIONS"],
    allow_headers=["*"],
)


@app.middleware("http")
async def access_log_middleware(request: Request, call_next):
    """请求级上下文绑定（request_id）与结构化访问耗时日志"""
    request_id = uuid4().hex[:12]
    structlog.contextvars.clear_contextvars()
    structlog.contextvars.bind_contextvars(request_id=request_id)
    started_at = time.perf_counter()

    try:
        response = await call_next(request)
    except Exception:
        duration_ms = round((time.perf_counter() - started_at) * 1000, 1)
        logger.exception(
            "HTTP 请求处理未捕获异常",
            method=request.method,
            path=request.url.path,
            status_code=500,
            duration_ms=duration_ms,
        )
        raise

    response.headers["X-Request-ID"] = request_id

    if request.url.path != "/health":
        duration_ms = round((time.perf_counter() - started_at) * 1000, 1)
        logger.info(
            "HTTP 请求处理完成",
            method=request.method,
            path=request.url.path,
            status_code=response.status_code,
            duration_ms=duration_ms,
        )
    return response


@app.exception_handler(RequestValidationError)
async def handle_validation_error(request: Request, exc: RequestValidationError) -> JSONResponse:
    """统一 422 请求校验错误响应格式，与 docs/protocol.md 保持一致"""
    errors = jsonable_encoder(exc.errors())
    first_msg = errors[0].get("msg") if errors else "请求参数校验失败"
    logger.warning(
        "请求参数校验失败",
        path=str(request.url.path),
        error_count=len(errors),
    )
    return JSONResponse(
        status_code=422,
        content={
            "code": "VALIDATION_ERROR",
            "message": str(first_msg or "请求参数校验失败"),
            "detail": errors,
        },
    )


@app.exception_handler(ApplicationError)
async def handle_application_error(request: Request, exc: ApplicationError) -> JSONResponse:
    """全局业务异常拦截器：将所有 ApplicationError 统一转为标准错误 JSON"""
    logger.warning(
        "业务异常响应",
        path=str(request.url.path),
        code=exc.code,
        status_code=exc.status_code,
        message=exc.message,
    )
    return JSONResponse(
        status_code=exc.status_code,
        content={
            "code": exc.code,
            "message": exc.message,
            "detail": exc.detail,
        },
    )


@app.get("/health", summary="健康检查")
async def health_check() -> dict[str, str]:
    return {"status": "ok"}


app.include_router(auth_router)
app.include_router(chat_thread_router)
app.include_router(chat_router)
app.include_router(knowledge_router)
app.include_router(meta_router)


if __name__ == "__main__":
    uvicorn.run(
        "app.main:app",
        host=settings.app.host,
        port=settings.app.port,
        reload=False,
        loop="asyncio:SelectorEventLoop" if sys.platform == "win32" else "auto",
    )
