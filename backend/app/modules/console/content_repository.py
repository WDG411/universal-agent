# 控制台系统公告与发信邮箱池数据访问子仓储。

from datetime import datetime, timezone
from uuid import UUID

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.redis import active_announcements_key, cache_delete
from app.infra.system_models import SystemAnnouncement, SystemMailAccount


class ConsoleContentRepository:
    session: AsyncSession

    # -------------------------------------------------------------------------
    # 系统公告
    # -------------------------------------------------------------------------

    async def list_announcements(self, *, published_only: bool = False) -> list[SystemAnnouncement]:
        stmt = select(SystemAnnouncement)
        if published_only:
            stmt = stmt.where(SystemAnnouncement.published.is_(True))
        stmt = stmt.order_by(SystemAnnouncement.updated_at.desc())
        return list((await self.session.scalars(stmt)).all())

    async def get_announcement(self, announcement_id: UUID) -> SystemAnnouncement | None:
        return await self.session.get(SystemAnnouncement, announcement_id)

    async def create_announcement(
        self, *, title: str, content: str, level: str, published: bool, created_by: int,
    ) -> SystemAnnouncement:
        now = datetime.now(timezone.utc)
        record = SystemAnnouncement(
            title=title.strip(),
            content=content.strip(),
            level=level,
            published=published,
            created_by=created_by,
            created_at=now,
            updated_at=now,
        )
        self.session.add(record)
        await self.session.commit()
        await self.session.refresh(record)
        await cache_delete(active_announcements_key())
        return record

    async def update_announcement(
        self, record: SystemAnnouncement, *, title: str, content: str, level: str, published: bool,
    ) -> SystemAnnouncement:
        record.title = title.strip()
        record.content = content.strip()
        record.level = level
        record.published = published
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        await cache_delete(active_announcements_key())
        return record

    async def toggle_announcement(self, record: SystemAnnouncement, published: bool) -> SystemAnnouncement:
        record.published = published
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        await cache_delete(active_announcements_key())
        return record

    async def delete_announcement(self, record: SystemAnnouncement) -> None:
        await self.session.delete(record)
        await self.session.commit()
        await cache_delete(active_announcements_key())

    # -------------------------------------------------------------------------
    # 发信邮箱池（system.mail_accounts）
    # -------------------------------------------------------------------------

    async def list_mail_accounts(self) -> list[SystemMailAccount]:
        stmt = select(SystemMailAccount).order_by(
            SystemMailAccount.priority.asc(),
            SystemMailAccount.created_at.asc(),
        )
        return list((await self.session.scalars(stmt)).all())

    async def get_mail_account(self, account_id: UUID) -> SystemMailAccount | None:
        return await self.session.get(SystemMailAccount, account_id)

    async def create_mail_account(
        self,
        *,
        name: str,
        smtp_host: str,
        smtp_port: int,
        use_tls: bool,
        username: str,
        password_ciphertext: bytes,
        from_email: str,
        from_name: str,
        enabled: bool,
        priority: int,
    ) -> SystemMailAccount:
        now = datetime.now(timezone.utc)
        record = SystemMailAccount(
            name=name.strip(),
            smtp_host=smtp_host.strip(),
            smtp_port=smtp_port,
            use_tls=use_tls,
            username=username.strip(),
            password_ciphertext=password_ciphertext,
            from_email=from_email,
            from_name=from_name.strip(),
            enabled=enabled,
            priority=priority,
            created_at=now,
            updated_at=now,
        )
        self.session.add(record)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def update_mail_account(
        self,
        record: SystemMailAccount,
        *,
        name: str,
        smtp_host: str,
        smtp_port: int,
        use_tls: bool,
        username: str,
        password_ciphertext: bytes | None,
        from_email: str,
        from_name: str,
        enabled: bool,
        priority: int,
    ) -> SystemMailAccount:
        record.name = name.strip()
        record.smtp_host = smtp_host.strip()
        record.smtp_port = smtp_port
        record.use_tls = use_tls
        record.username = username.strip()
        if password_ciphertext is not None:
            record.password_ciphertext = password_ciphertext
        record.from_email = from_email
        record.from_name = from_name.strip()
        record.enabled = enabled
        record.priority = priority
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def toggle_mail_account(self, record: SystemMailAccount, enabled: bool) -> SystemMailAccount:
        record.enabled = enabled
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def delete_mail_account(self, record: SystemMailAccount) -> None:
        await self.session.delete(record)
        await self.session.commit()
