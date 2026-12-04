from contextlib import asynccontextmanager
from datetime import timedelta
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest
from sqlalchemy.dialects import postgresql

from app.infra.maintenance import MaintenanceJob, PeriodicMaintenanceRunner
from app.modules.auth import sessions as auth_sessions
from app.modules.runs import repository as runs_repo


@pytest.mark.asyncio
async def test_periodic_maintenance_runner_isolates_failures():
    executed: list[str] = []

    async def failing_job():
        executed.append("fail")
        raise RuntimeError("transient db error")

    async def healthy_job():
        executed.append("ok")
        return 3

    runner = PeriodicMaintenanceRunner([
        MaintenanceJob("fail", failing_job),
        MaintenanceJob("ok", healthy_job),
    ])
    results = await runner.run_once()
    assert executed == ["fail", "ok"]
    assert results == {"fail": None, "ok": 3}


@pytest.mark.asyncio
async def test_recover_stale_running_updates_running_attempts(monkeypatch):
    captured_sql: list[str] = []
    committed = False

    class FakeResult:
        def all(self):
            return [(uuid4(),), (uuid4(),)]

    class FakeSession:
        async def execute(self, stmt):
            captured_sql.append(str(stmt.compile(dialect=postgresql.dialect())))
            return FakeResult()

        async def commit(self):
            nonlocal committed
            committed = True

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession()

    monkeypatch.setattr(runs_repo, "open_session", fake_open_session)
    recovered = await runs_repo.RunAttemptRepository().recover_stale_running(older_than=timedelta(minutes=15))
    assert recovered == 2
    assert committed is True
    assert "conversation.run_attempts" in captured_sql[0]
    assert "status =" in captured_sql[0]
    assert "created_at <=" in captured_sql[0]


@pytest.mark.asyncio
async def test_cleanup_expired_sessions_deletes_sessions_and_used_tokens(monkeypatch):
    executed_sql: list[str] = []
    committed = False
    sid = uuid4()

    class FakeResult:
        def __init__(self, rows):
            self._rows = rows

        def all(self):
            return self._rows

    class FakeSession:
        def __init__(self):
            self._scalar_calls = 0

        async def scalars(self, stmt):
            executed_sql.append(str(stmt.compile(dialect=postgresql.dialect())))
            self._scalar_calls += 1
            if self._scalar_calls == 1:
                return [sid]
            return [b"hash-1", b"hash-2"]

        async def execute(self, stmt):
            executed_sql.append(str(stmt.compile(dialect=postgresql.dialect())))
            if "identity.sessions" in executed_sql[-1]:
                return FakeResult([(sid,)])
            return FakeResult([(b"hash-1",), (b"hash-2",)])

        async def commit(self):
            nonlocal committed
            committed = True

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession()

    monkeypatch.setattr(auth_sessions, "open_session", fake_open_session)
    sessions_deleted, tokens_deleted = await auth_sessions.cleanup_expired_sessions()
    assert (sessions_deleted, tokens_deleted) == (1, 2)
    assert committed is True
    assert any("DELETE FROM identity.sessions" in sql for sql in executed_sql)
    assert any("DELETE FROM identity.refresh_tokens" in sql for sql in executed_sql)


@pytest.mark.asyncio
async def test_cleanup_orphan_checkpoints_deletes_all_three_tables(monkeypatch):
    from app.infra import checkpointer as cp

    deleted_tables: list[str] = []
    committed = False

    class FakeSession:
        async def scalars(self, stmt, params):
            assert params["batch_size"] == 50
            return ["orphan-thread-1", "orphan-thread-2"]

        async def execute(self, stmt, params):
            assert params["ids"] == ["orphan-thread-1", "orphan-thread-2"]
            deleted_tables.append(str(stmt))

        async def commit(self):
            nonlocal committed
            committed = True

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession()

    monkeypatch.setattr(cp, "open_session", fake_open_session)
    count = await cp.cleanup_orphan_checkpoints(batch_size=50)
    assert count == 2
    assert committed is True
    assert len(deleted_tables) == 3
    assert "checkpoint.checkpoint_writes" in deleted_tables[0]
    assert "checkpoint.checkpoint_blobs" in deleted_tables[1]
    assert "checkpoint.checkpoints" in deleted_tables[2]


@pytest.mark.asyncio
async def test_delete_thread_deletes_checkpoint_before_thread_row():
    from contextlib import contextmanager
    from app.modules.conversations.router import delete_thread

    order: list[str] = []
    tid = uuid4()
    thread = SimpleNamespace(id=tid, user_id=1)

    class FakeGate:
        @contextmanager
        def reserve(self, thread_id):
            assert thread_id == tid
            yield

    class FakeCheckpointer:
        async def adelete_thread(self, thread_id: str):
            assert thread_id == str(tid)
            order.append("checkpointer")

    class FakeService:
        async def require_owned(self, user_id, thread_id):
            return thread

        async def delete_thread(self, target):
            assert target is thread
            order.append("thread")

    request = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(run_gate=FakeGate(), checkpointer=FakeCheckpointer())))
    payload = SimpleNamespace(thread_id=tid)
    user = SimpleNamespace(id=1)
    await delete_thread(request, payload, user, FakeService())
    assert order == ["checkpointer", "thread"]

    # If checkpointer deletion fails, business thread row must NOT be deleted.
    order.clear()
    failing_cp = SimpleNamespace(adelete_thread=AsyncMock(side_effect=RuntimeError("checkpoint timeout")))
    failing_req = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(run_gate=FakeGate(), checkpointer=failing_cp)))
    with pytest.raises(RuntimeError, match="checkpoint timeout"):
        await delete_thread(failing_req, payload, user, FakeService())
    assert order == []
