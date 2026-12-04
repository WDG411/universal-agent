# FastAPI 进程入口。create_app 装配 HTTP 中间件与路由，实际连接和后台任务交给 lifespan。

import sys  # 读取操作系统标识及模块运行环境。

from fastapi import FastAPI  # 声明 ASGI 应用或使用其依赖注入。
import uvicorn  # 运行 ASGI 应用。

from app.bootstrap import lifespan  # 在接收请求前装配依赖，停机后按顺序释放资源。
from app.core.config import settings  # 获取环境解析后的服务名、端口和调试设置。
from app.core.logging import configure_logging  # 初始化日志配置。
from app.http import configure_http  # 安装跨域、日志与错误处理。
from app.modules.auth.router import router as auth_router
from app.modules.console.router import announcements_router, router as console_router  # 注册登录、注册和当前用户查询。
from app.modules.conversations.router import router as conversations_router  # 注册会话列表、历史及重命名。
from app.modules.knowledge.router import router as knowledge_router  # 注册上传、入库、知识库通知和召回接口。
from app.modules.models.router import router as models_router  # 注册模型目录查询和管理员写入。
from app.modules.runs.router import router as runs_router  # 注册对话流与 HITL 恢复。
from app.modules.voice.router import router as voice_router


# 轻量存活探针，用于代理和本地启动验证。外部依赖的初始化由应用启动阶段负责。
async def health_check() -> dict[str, str]:  # 轻量存活探针，用于代理和本地启动验证。外部依赖的初始化由应用启动阶段负责。
    return {"status": "ok"}  # 返回轻量进程存活状态，基础设施检查由启动阶段完成。


# 应用工厂供正常启动与测试共用。所有业务路由使用自己的路径前缀与鉴权依赖。
def create_app() -> FastAPI:  # 应用工厂供正常启动与测试共用。所有业务路由使用自己的路径前缀与鉴权依赖。
    configure_logging(settings.logging.level)  # 初始化日志配置。
    application = FastAPI(title=settings.app.name, debug=settings.app.debug, lifespan=lifespan)  # 集中定义 API 文档标题、调试模式和应用生命周期。
    configure_http(application)  # 安装跨域、日志与错误处理。
    application.add_api_route("/health", health_check, methods=["GET"], summary="健康检查")  # 注册不要求登录的存活探针。
    for router in (auth_router, console_router, announcements_router, conversations_router, runs_router, knowledge_router, models_router, voice_router):
        application.include_router(router)  # 把各模块自己的前缀、端点和依赖纳入应用。
    return application  # 将完整 ASGI 实例交给启动入口或测试客户端。


app = create_app()  # 实例化 Uvicorn 模块入口所引用的 ASGI 应用。


# Windows 使用 SelectorEventLoop，兼容 psycopg 的异步连接；以模块字符串启动可让 Uvicorn 正常导入应用。
if __name__ == "__main__":  # 直接运行模块时启动服务，供测试导入时只提供应用实例。
    uvicorn.run(  # 启动 ASGI 服务并监听配置指定的接口。
        "app.main:app",  # 指向本模块导出的 FastAPI 应用。
        host=settings.app.host,  # 决定服务的监听网卡，开发默认只绑定回环。
        port=settings.app.port,  # 与前端代理转发目标保持一致。
        reload=False,  # 直接运行单个开发服务进程，避免子进程重复初始化。
        loop="asyncio:SelectorEventLoop" if sys.platform == "win32" else "auto",  # Windows 使用 psycopg 兼容的事件循环，其余平台由 Uvicorn 选择。
    )  # 结束当前多行表达式。
