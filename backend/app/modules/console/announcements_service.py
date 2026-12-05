# 控制台系统公告子域服务：公告 CRUD、上下线切换与生效/全量公告 Redis 缓存读取。

from app.core.exceptions import NotFoundError
from app.core.logging import get_logger
from app.infra.redis import (
    ANNOUNCEMENTS_CACHE_TTL_SECONDS,
    active_announcements_key,
    cache_delete,
    cache_get_json,
    cache_set_json,
    console_announcements_key,
)
from app.modules.auth.models import User

from .repository import ConsoleRepository
from .schemas import (
    AnnouncementItem,
    CreateAnnouncementRequest,
    DeleteAnnouncementRequest,
    ToggleAnnouncementRequest,
    UpdateAnnouncementRequest,
)

logger = get_logger(__name__)


class ConsoleAnnouncementsService:
    """封装系统公告管理用例，对公开生效公告与控制台全量公告均启用 Redis 缓存。"""

    def __init__(self, repo: ConsoleRepository) -> None:
        self.repo = repo

    async def list_announcements(self, *, published_only: bool = False) -> list[AnnouncementItem]:
        cache_k = active_announcements_key() if published_only else console_announcements_key()
        cached = await cache_get_json(cache_k)
        if isinstance(cached, list):
            try:
                return [AnnouncementItem.model_validate(item) for item in cached]
            except Exception:
                pass
        rows = await self.repo.list_announcements(published_only=published_only)
        items = [AnnouncementItem.model_validate(row) for row in rows]
        await cache_set_json(
            cache_k,
            [item.model_dump(mode="json") for item in items],
            ttl_seconds=ANNOUNCEMENTS_CACHE_TTL_SECONDS,
        )
        return items

    async def create_announcement(self, actor: User, request: CreateAnnouncementRequest) -> AnnouncementItem:
        record = await self.repo.create_announcement(
            title=request.title,
            content=request.content,
            level=request.level,
            published=request.published,
            created_by=actor.id,
        )
        await cache_delete(console_announcements_key())
        logger.info("管理员新建公告", actor_id=actor.id, announcement_id=str(record.id), published=record.published)
        return AnnouncementItem.model_validate(record)

    async def update_announcement(self, actor: User, request: UpdateAnnouncementRequest) -> AnnouncementItem:
        record = await self.repo.get_announcement(request.id)
        if record is None:
            raise NotFoundError("公告不存在", code="ANNOUNCEMENT_NOT_FOUND")
        updated = await self.repo.update_announcement(
            record,
            title=request.title,
            content=request.content,
            level=request.level,
            published=request.published,
        )
        await cache_delete(console_announcements_key())
        logger.info("管理员更新公告", actor_id=actor.id, announcement_id=str(updated.id))
        return AnnouncementItem.model_validate(updated)

    async def toggle_announcement(self, actor: User, request: ToggleAnnouncementRequest) -> AnnouncementItem:
        record = await self.repo.get_announcement(request.id)
        if record is None:
            raise NotFoundError("公告不存在", code="ANNOUNCEMENT_NOT_FOUND")
        updated = await self.repo.toggle_announcement(record, request.published)
        await cache_delete(console_announcements_key())
        logger.info("管理员切换公告发布状态", actor_id=actor.id, announcement_id=str(updated.id), published=updated.published)
        return AnnouncementItem.model_validate(updated)

    async def delete_announcement(self, actor: User, request: DeleteAnnouncementRequest) -> None:
        record = await self.repo.get_announcement(request.id)
        if record is None:
            raise NotFoundError("公告不存在", code="ANNOUNCEMENT_NOT_FOUND")
        await self.repo.delete_announcement(record)
        await cache_delete(console_announcements_key())
        logger.info("管理员删除公告", actor_id=actor.id, announcement_id=str(request.id))
