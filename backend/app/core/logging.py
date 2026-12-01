# 配置 structlog 的输出链路，让访问日志、模型装配日志和后台任务日志采用一致的结构。

from __future__ import annotations

import logging
import sys
from typing import Any

import structlog


# 应用工厂初始化日志时注册处理器和等级映射，使上下文中的请求 ID 可参与结构化输出。
def configure_logging(level: str = "INFO") -> None:
    """初始化标准 logging 与 structlog 彩色结构化控制台日志"""
    log_level = _log_level(level)

    root_logger = logging.getLogger()
    root_logger.setLevel(log_level)
    root_logger.handlers.clear()

    console_handler = logging.StreamHandler(sys.stdout)
    console_handler.setLevel(log_level)
    console_handler.setFormatter(logging.Formatter("%(message)s"))
    root_logger.addHandler(console_handler)

    processors: list[Any] = [
        structlog.contextvars.merge_contextvars,
        structlog.stdlib.add_logger_name,
        structlog.stdlib.add_log_level,
        structlog.processors.TimeStamper(fmt="%Y-%m-%d %H:%M:%S", utc=False),
        structlog.stdlib.PositionalArgumentsFormatter(),
        structlog.processors.StackInfoRenderer(),
        structlog.processors.format_exc_info,
        structlog.dev.ConsoleRenderer(colors=True),
    ]

    structlog.configure(
        processors=processors,
        wrapper_class=structlog.stdlib.BoundLogger,
        logger_factory=structlog.stdlib.LoggerFactory(),
        cache_logger_on_first_use=True,
    )

    logging.getLogger("sqlalchemy.engine").setLevel(
        logging.INFO if log_level == logging.DEBUG else logging.WARNING
    )
    logging.getLogger("httpx").setLevel(logging.WARNING)
    logging.getLogger("httpcore").setLevel(logging.WARNING)


# 按模块名绑定日志来源，排查时可以定位到 HTTP、运行引擎或存储层。
def get_logger(name: str) -> structlog.stdlib.BoundLogger:
    return structlog.get_logger(name)


def _log_level(level: str) -> int:
    return getattr(logging, level.strip().upper(), logging.INFO)
