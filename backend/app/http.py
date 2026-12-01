# 统一处理 CORS、请求追踪和错误序列化。路由与服务可以直接抛出业务错误，前端接收稳定的错误码结构。

import time
from uuid import uuid4

from fastapi import FastAPI, Request
from fastapi.encoders import jsonable_encoder
from fastapi.exceptions import RequestValidationError
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import JSONResponse
import structlog

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger

logger = get_logger(__name__)


# 在进入路由前绑定请求 ID。响应启动时将同一个 ID 写回头部，便于对照浏览器网络面板和后端日志。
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


# 把 FastAPI 输入校验失败转换为统一的 422 结构，保留逐字段的校验细节。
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


# 业务异常自身声明 HTTP 状态与错误码，适配器负责映射为错误响应。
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


# 集中注册跨域、访问日志和异常适配器，让每个路由沿用一致的 HTTP 规则。
def configure_http(app: FastAPI) -> None:
    app.add_middleware(
        CORSMiddleware,
        allow_origins=settings.app.cors_origins,
        allow_credentials=True,
        allow_methods=["GET", "POST", "OPTIONS"],
        allow_headers=["*"],
    )
    app.middleware("http")(access_log_middleware)
    app.add_exception_handler(RequestValidationError, handle_validation_error)
    app.add_exception_handler(ApplicationError, handle_application_error)
