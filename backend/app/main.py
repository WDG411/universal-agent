# FastAPI 进程入口。create_app 装配 HTTP 中间件与路由，实际连接和后台任务交给 lifespan。

import sys

from fastapi import FastAPI
import uvicorn

from app.bootstrap import lifespan
from app.core.config import settings
from app.core.logging import configure_logging
from app.http import configure_http
from app.modules.auth.router import router as auth_router
from app.modules.conversations.router import router as conversations_router
from app.modules.knowledge.router import router as knowledge_router
from app.modules.models.router import router as models_router
from app.modules.runs.router import router as runs_router


# 轻量存活探针，用于代理和本地启动验证。外部依赖的初始化由应用启动阶段负责。
async def health_check() -> dict[str, str]:
    return {"status": "ok"}


# 应用工厂供正常启动与测试共用。所有业务路由使用自己的路径前缀与鉴权依赖。
def create_app() -> FastAPI:
    configure_logging(settings.logging.level)
    application = FastAPI(title=settings.app.name, debug=settings.app.debug, lifespan=lifespan)
    configure_http(application)
    application.add_api_route("/health", health_check, methods=["GET"], summary="健康检查")
    for router in (auth_router, conversations_router, runs_router, knowledge_router, models_router):
        application.include_router(router)
    return application


app = create_app()


# Windows 使用 SelectorEventLoop，兼容 psycopg 的异步连接；以模块字符串启动可让 Uvicorn 正常导入应用。
if __name__ == "__main__":
    uvicorn.run(
        "app.main:app",
        host=settings.app.host,
        port=settings.app.port,
        reload=False,
        loop="asyncio:SelectorEventLoop" if sys.platform == "win32" else "auto",
    )
