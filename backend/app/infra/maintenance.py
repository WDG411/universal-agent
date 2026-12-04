"""周期性后台维护调度器：隔离执行清理与僵尸状态回收任务。"""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable, Sequence
from dataclasses import dataclass

from app.core.logging import get_logger

logger = get_logger(__name__)

MaintenanceCallback = Callable[[], Awaitable[object]]


@dataclass(frozen=True, slots=True)
class MaintenanceJob:
    name: str
    run: MaintenanceCallback


class PeriodicMaintenanceRunner:
    """按固定间隔顺序执行一组维护任务，单任务异常不影响其余任务与循环。"""

    def __init__(
        self,
        jobs: Sequence[MaintenanceJob],
        *,
        interval_seconds: float = 3600.0,
        initial_delay_seconds: float = 60.0,
    ) -> None:
        self._jobs = tuple(jobs)
        self._interval_seconds = interval_seconds
        self._initial_delay_seconds = initial_delay_seconds

    async def run_once(self) -> dict[str, object]:
        results: dict[str, object] = {}
        for job in self._jobs:
            try:
                outcome = await job.run()
                results[job.name] = outcome
            except asyncio.CancelledError:
                raise
            except Exception:
                logger.exception("后台维护任务执行失败", job=job.name)
                results[job.name] = None
        return results

    async def run_forever(self) -> None:
        if self._initial_delay_seconds > 0:
            await asyncio.sleep(self._initial_delay_seconds)
        while True:
            await self.run_once()
            await asyncio.sleep(self._interval_seconds)
