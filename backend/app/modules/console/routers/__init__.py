"""系统管理控制台子路由包。"""

from .content_router import announcements_router, router as content_router
from .deps import get_analytics_service, get_console_service
from .mail_router import router as mail_router
from .roles_router import router as roles_router
from .users_router import router as users_router

__all__ = [
    "announcements_router",
    "content_router",
    "get_analytics_service",
    "get_console_service",
    "mail_router",
    "roles_router",
    "users_router",
]
