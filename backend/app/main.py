# FastAPI 进程入口。create_app 装配 HTTP 中间件与路由，实际连接和后台任务交给 lifespan。

import asyncio  # 并发探测外部依赖就绪状态并设置超时上限。
import os  # 读取部署注入的版本与时间环境变量。
import sys  # 读取操作系统标识及模块运行环境。

from fastapi import FastAPI  # 声明 ASGI 应用或使用其依赖注入。
from fastapi.responses import JSONResponse  # 就绪探针降级时返回 503 状态码。
import uvicorn  # 运行 ASGI 应用。

from app.bootstrap import lifespan  # 在接收请求前装配依赖，停机后按顺序释放资源。
from app.core.config import settings  # 获取环境解析后的服务名、端口和调试设置。
from app.core.logging import configure_logging  # 初始化日志配置。
from app.http import configure_http  # 安装跨域、日志与错误处理。
from app.modules.app_updates.router import router as app_updates_router
from app.modules.auth.router import router as auth_router
from app.modules.console.router import announcements_router, router as console_router  # 注册登录、注册和当前用户查询。
from app.modules.conversations.router import router as conversations_router  # 注册会话列表、历史及重命名。
from app.modules.knowledge.router import router as knowledge_router  # 注册上传、入库、知识库通知和召回接口。
from app.modules.models.router import router as models_router  # 注册模型目录查询和管理员写入。
from app.modules.runs.router import router as runs_router  # 注册对话流与 HITL 恢复。
from app.modules.voice.router import router as voice_router


def build_health_payload() -> dict[str, str | None]:
    """组装轻量存活探针响应，附带部署注入的 git_sha 与 deployed_at 供发布验收校验。"""
    git_sha = os.environ.get("APP_GIT_SHA", "").strip() or None
    deployed_at = os.environ.get("APP_DEPLOYED_AT", "").strip() or None
    return {
        "status": "ok",
        "git_sha": git_sha,
        "deployed_at": deployed_at,
    }


# 轻量存活探针，用于代理、发布版本验收和本地启动验证。外部依赖的初始化由应用启动阶段负责。
async def health_check() -> dict[str, str | None]:
    return build_health_payload()


async def _probe_dependency(name: str, coro, *, timeout: float = 3.0) -> tuple[str, str]:
    try:
        async with asyncio.timeout(timeout):
            await coro
        return name, "ok"
    except Exception as exc:  # noqa: BLE001
        return name, f"error: {type(exc).__name__}"


async def _probe_milvus_tcp() -> None:
    _, writer = await asyncio.open_connection(settings.rag.milvus_host, settings.rag.milvus_port)
    writer.close()
    await writer.wait_closed()


async def readiness_check() -> JSONResponse:
    """全量依赖就绪探针：主动检测 PostgreSQL、Redis、MinIO 与 Milvus，任一故障返回 503。"""
    from app.infra.database import check_database
    from app.infra.object_storage import get_object_storage
    from app.infra.redis import get_redis

    results = await asyncio.gather(
        _probe_dependency("postgres", check_database()),
        _probe_dependency("redis", get_redis().ping()),
        _probe_dependency("minio", get_object_storage().check_health()),
        _probe_dependency("milvus", _probe_milvus_tcp()),
    )
    checks = dict(results)
    all_ok = all(status == "ok" for status in checks.values())
    payload: dict[str, object] = {
        **build_health_payload(),
        "status": "ok" if all_ok else "degraded",
        "checks": checks,
    }
    return JSONResponse(content=payload, status_code=200 if all_ok else 503)


# 应用工厂供正常启动与测试共用。所有业务路由使用自己的路径前缀与鉴权依赖。
def create_app() -> FastAPI:
    configure_logging(settings.logging.level)
    application = FastAPI(title=settings.app.name, debug=settings.app.debug, lifespan=lifespan)
    configure_http(application)
    application.add_api_route("/health", health_check, methods=["GET"], summary="健康检查")
    application.add_api_route("/health/ready", readiness_check, methods=["GET"], summary="全量依赖就绪检查")
    for router in (
        auth_router,
        console_router,
        announcements_router,
        conversations_router,
        runs_router,
        knowledge_router,
        models_router,
        voice_router,
        app_updates_router,
    ):
        application.include_router(router)
    return application


app = create_app()  # 实例化 Uvicorn 模块入口所引用的 ASGI 应用。


# Windows 使用 SelectorEventLoop，兼容 psycopg 的异步连接；timeout_graceful_shutdown=5 避免 SSE 长连接拖死停机重启。
if __name__ == "__main__":
    uvicorn.run(
        "app.main:app",
        host=settings.app.host,
        port=settings.app.port,
        reload=False,
        proxy_headers=True,
        forwarded_allow_ips="127.0.0.1",
        timeout_graceful_shutdown=5,
        loop="asyncio:SelectorEventLoop" if sys.platform == "win32" else "auto",
    )
