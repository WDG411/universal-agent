# 配置 structlog 的输出链路，让访问日志、模型装配日志和后台任务日志采用一致的结构。

from __future__ import annotations  # 引入 annotations，供下文使用。

import logging  # 使用标准库日志等级与输出。
import sys  # 读取操作系统标识及模块运行环境。
from typing import Any  # 引入 Any，供下文使用。

import structlog  # 构造带键值上下文的日志。


# 应用工厂初始化日志时注册处理器和等级映射，使上下文中的请求 ID 可参与结构化输出。
def configure_logging(level: str = "INFO") -> None:  # 应用工厂初始化日志时注册处理器和等级映射，使上下文中的请求 ID 可参与结构化输出。
    """初始化标准 logging 与 structlog 彩色结构化控制台日志"""
    log_level = _log_level(level)  # _log_level 的结果，结果存入log_level。

    root_logger = logging.getLogger()  # getLogger 的结果，结果存入root_logger。
    root_logger.setLevel(log_level)  # 调用 setLevel 处理当前值。
    root_logger.handlers.clear()  # 执行 clear 步骤。

    console_handler = logging.StreamHandler(sys.stdout)  # 创建 StreamHandler 实例，结果存入console_handler。
    console_handler.setLevel(log_level)  # 调用 setLevel 处理当前值。
    console_handler.setFormatter(logging.Formatter("%(message)s"))  # 调用 setFormatter 处理当前值。
    root_logger.addHandler(console_handler)  # 调用 addHandler 处理当前值。

    processors: list[Any] = [  # 设置processors并声明其类型。
        structlog.contextvars.merge_contextvars,  # 使用structlog作为当前表达式的输入。
        structlog.stdlib.add_logger_name,  # 使用structlog作为当前表达式的输入。
        structlog.stdlib.add_log_level,  # 使用structlog作为当前表达式的输入。
        structlog.processors.TimeStamper(fmt="%Y-%m-%d %H:%M:%S", utc=False),  # 为调用传入 utc。
        structlog.stdlib.PositionalArgumentsFormatter(),  # 使用structlog作为当前表达式的输入。
        structlog.processors.StackInfoRenderer(),  # 使用structlog作为当前表达式的输入。
        structlog.processors.format_exc_info,  # 使用structlog作为当前表达式的输入。
        structlog.dev.ConsoleRenderer(colors=True),  # 为调用传入 colors。
    ]  # 结束当前集合。

    structlog.configure(  # 调用 configure 处理当前值。
        processors=processors,  # 为调用传入 processors。
        wrapper_class=structlog.stdlib.BoundLogger,  # 为调用传入 wrapper_class。
        logger_factory=structlog.stdlib.LoggerFactory(),  # 为调用传入 logger_factory。
        cache_logger_on_first_use=True,  # 为调用传入 cache_logger_on_first_use。
    )  # 结束参数声明，进入函数体。

    logging.getLogger("sqlalchemy.engine").setLevel(  # 调用 setLevel 处理当前值。
        logging.INFO if log_level == logging.DEBUG else logging.WARNING  # 使用logging作为当前表达式的输入。
    )  # 结束参数声明，进入函数体。
    logging.getLogger("httpx").setLevel(logging.WARNING)  # 调用 setLevel 处理当前值。
    logging.getLogger("httpcore").setLevel(logging.WARNING)  # 调用 setLevel 处理当前值。


# 按模块名绑定日志来源，排查时可以定位到 HTTP、运行引擎或存储层。
def get_logger(name: str) -> structlog.stdlib.BoundLogger:  # 按模块名绑定日志来源，排查时可以定位到 HTTP、运行引擎或存储层。
    return structlog.get_logger(name)  # 返回获取结构化日志器。


def _log_level(level: str) -> int:  # 声明 _log_level 入口，具体输入和返回值由签名约束。
    return getattr(logging, level.strip().upper(), logging.INFO)  # 返回getattr 的结果。
