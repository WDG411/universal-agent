# 统一处理 CORS、请求追踪和错误序列化。路由与服务可以直接抛出业务错误，前端接收稳定的错误码结构。

import time  # 读取计时器或系统时钟。
from uuid import uuid4  # 生成独立的随机标识。

from fastapi import FastAPI, Request  # 声明 ASGI 应用或使用其依赖注入，并读取请求上下文及应用状态。
from fastapi.encoders import jsonable_encoder  # 引入 jsonable_encoder，供下文使用。
from fastapi.exceptions import RequestValidationError  # 引入 RequestValidationError，供下文使用。
from fastapi.middleware.cors import CORSMiddleware  # 引入 CORSMiddleware，供下文使用。
from fastapi.responses import JSONResponse  # 引入 JSONResponse，供下文使用。
import structlog  # 构造带键值上下文的日志。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.exceptions import ApplicationError  # 引入 ApplicationError，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


# 在进入路由前绑定请求 ID。响应启动时将同一个 ID 写回头部，便于对照浏览器网络面板和后端日志。
async def access_log_middleware(request: Request, call_next):  # 在进入路由前绑定请求 ID。响应启动时将同一个 ID 写回头部，便于对照浏览器网络面板和后端日志。
    """请求级上下文绑定（request_id）与结构化访问耗时日志"""
    request_id = uuid4().hex[:12]  # 设置请求跟踪 ID。
    structlog.contextvars.clear_contextvars()  # 执行 clear_contextvars 步骤。
    structlog.contextvars.bind_contextvars(request_id=request_id)  # 调用 bind_contextvars 处理当前值。
    started_at = time.perf_counter()  # perf_counter 的结果，结果存入started_at。

    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        response = await call_next(request)  # 等待call_next 的结果，结果存入HTTP 响应。
    except Exception:  # 捕获Exception并进入恢复或响应处理。
        duration_ms = round((time.perf_counter() - started_at) * 1000, 1)  # round 的结果，结果存入duration_ms。
        logger.exception(  # 记录异常及调用栈。
            "HTTP 请求处理未捕获异常",  # 提供当前调用所需的文本或标识。
            method=request.method,  # 为调用传入 method。
            path=request.url.path,  # 为调用传入 path。
            status_code=500,  # 提供HTTP 状态码。
            duration_ms=duration_ms,  # 为调用传入 duration_ms。
        )  # 结束参数声明，进入函数体。
        raise  # 保留原异常与调用栈继续向外传播。

    response.headers["X-Request-ID"] = request_id  # 设置response.headers['X-Request-ID']。

    if request.url.path != "/health":  # 仅当条件成立时执行：当前请求的 url的 path不同于「/health」。
        duration_ms = round((time.perf_counter() - started_at) * 1000, 1)  # round 的结果，结果存入duration_ms。
        logger.info(  # 记录关键运行进展。
            "HTTP 请求处理完成",  # 提供当前调用所需的文本或标识。
            method=request.method,  # 为调用传入 method。
            path=request.url.path,  # 为调用传入 path。
            status_code=response.status_code,  # 提供HTTP 状态码。
            duration_ms=duration_ms,  # 为调用传入 duration_ms。
        )  # 结束参数声明，进入函数体。
    return response  # 返回HTTP 响应。


# 把 FastAPI 输入校验失败转换为统一的 422 结构，保留逐字段的校验细节。
async def handle_validation_error(request: Request, exc: RequestValidationError) -> JSONResponse:  # 把 FastAPI 输入校验失败转换为统一的 422 结构，保留逐字段的校验细节。
    """统一 422 请求校验错误响应格式，与 docs/protocol.md 保持一致"""
    # 输入错误可能携带原始请求或整个对象，包括密码和模型 API Key。仅返回字段位置与原因。
    errors = jsonable_encoder([  # jsonable_encoder 的结果，结果存入errors。
        {key: error[key] for key in ('loc', 'msg', 'type') if key in error}  # 使用key作为当前表达式的输入。
        for error in exc.errors()  # 持续消费当前序列的元素。
    ])  # 结束 jsonable_encoder 的参数列表。
    first_msg = errors[0].get("msg") if errors else "请求参数校验失败"  # 按当前条件为first_msg选择对应值。
    logger.warning(  # 记录需要排查的情况。
        "请求参数校验失败",  # 提供当前调用所需的文本或标识。
        path=str(request.url.path),  # 为调用传入 path。
        error_count=len(errors),  # 为调用传入 error_count。
    )  # 结束参数声明，进入函数体。
    return JSONResponse(  # 返回创建 JSONResponse 实例。
        status_code=422,  # 提供HTTP 状态码。
        content={  # 提供正文内容。
            "code": "VALIDATION_ERROR",  # 将code加入当前映射。
            "message": str(first_msg or "请求参数校验失败"),  # 将消息正文加入当前映射。
            "detail": errors,  # 将detail加入当前映射。
        },  # 结束当前键值映射。
    )  # 结束 JSONResponse 的参数列表。


# 业务异常自身声明 HTTP 状态与错误码，适配器负责映射为错误响应。
async def handle_application_error(request: Request, exc: ApplicationError) -> JSONResponse:  # 业务异常自身声明 HTTP 状态与错误码，适配器负责映射为错误响应。
    """全局业务异常拦截器：将所有 ApplicationError 统一转为标准错误 JSON"""
    logger.warning(  # 记录需要排查的情况。
        "业务异常响应",  # 提供当前调用所需的文本或标识。
        path=str(request.url.path),  # 为调用传入 path。
        code=exc.code,  # 为调用传入 code。
        status_code=exc.status_code,  # 提供HTTP 状态码。
        message=exc.message,  # 提供消息正文。
    )  # 结束参数声明，进入函数体。
    return JSONResponse(  # 返回创建 JSONResponse 实例。
        status_code=exc.status_code,  # 提供HTTP 状态码。
        content={  # 提供正文内容。
            "code": exc.code,  # 将code加入当前映射。
            "message": exc.message,  # 将消息正文加入当前映射。
            "detail": exc.detail,  # 将detail加入当前映射。
        },  # 结束当前键值映射。
    )  # 结束 JSONResponse 的参数列表。


# 集中注册跨域、访问日志和异常适配器，让每个路由沿用一致的 HTTP 规则。
def configure_http(app: FastAPI) -> None:  # 集中注册跨域、访问日志和异常适配器，让每个路由沿用一致的 HTTP 规则。
    app.add_middleware(  # 调用 add_middleware 处理当前值。
        CORSMiddleware,  # 使用CORSMiddleware作为当前表达式的输入。
        allow_origins=settings.app.cors_origins,  # 为调用传入 allow_origins。
        allow_credentials=True,  # 为调用传入 allow_credentials。
        allow_methods=["GET", "POST", "OPTIONS"],  # 为调用传入 allow_methods。
        allow_headers=["*"],  # 为调用传入 allow_headers。
        expose_headers=["X-Voice-Speed-Applied", "X-Request-ID"],  # 暴露语速标记与请求追踪头。
    )  # 结束参数声明，进入函数体。
    app.middleware("http")(access_log_middleware)  # 执行构造好的可调用对象。
    app.add_exception_handler(RequestValidationError, handle_validation_error)  # 调用 add_exception_handler 处理当前值。
    app.add_exception_handler(ApplicationError, handle_application_error)  # 调用 add_exception_handler 处理当前值。
