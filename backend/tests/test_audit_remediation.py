"""全量审查整改回归测试：覆盖 P1-1、P1-3、P2-2、P2-3、A-4 核心边界。"""

from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager
from datetime import timedelta
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest
from redis.exceptions import ConnectionError as RedisConnectionError

from app.core.exceptions import ApplicationError
from app.modules.runs.concurrency import RunGate, RunLeaseLostError
from app.modules.runs.engine.execution import RunCheckpoint
from app.modules.runs.events import RunEvent
from app.modules.runs.repository import RunAttemptRepository
from app.modules.runs.schemas import ChatResumeRequest
from app.modules.runs.service import ChatService


@pytest.mark.asyncio
async def test_p1_1_lease_lost_stops_old_holder_and_does_not_release_new_owner():
    """模拟续租失败与新请求接管：旧请求租约失效、阻止继续写入，且收尾不会释放新请求的锁。"""
    owners: dict[object, str] = {}
    released_attempts: list[tuple[object, str]] = []
    renew_calls = 0

    class TakeoverBackend:
        async def acquire(self, thread_id, token, ttl_seconds):
            if thread_id in owners:
                return False
            owners[thread_id] = token
            return True

        async def renew(self, thread_id, token, ttl_seconds):
            nonlocal renew_calls
            renew_calls += 1
            return owners.get(thread_id) == token

        async def release(self, thread_id, token):
            released_attempts.append((thread_id, token))
            if owners.get(thread_id) == token:
                del owners[thread_id]

    gate = RunGate(TakeoverBackend(), ttl_seconds=0.3, renew_interval_seconds=0.04)
    tid = uuid4()

    async with gate.reserve(tid) as old_lease:
        assert old_lease.is_valid
        # 模拟 Redis TTL 过期后被新请求接管
        owners[tid] = "new-owner-token"
        await asyncio.wait_for(old_lease.lost.wait(), timeout=0.5)
        assert not old_lease.is_valid
        with pytest.raises(RunLeaseLostError):
            old_lease.ensure_valid()

    # 旧持有者退出时不得释放新持有者的锁
    assert owners[tid] == "new-owner-token"
    assert renew_calls >= 1


@pytest.mark.asyncio
async def test_p1_1_redis_outage_bounds_lease_to_ttl_deadline():
    """Redis 持续不可达时，租约最多维持到原 TTL 截止时间，不会无限续期。"""

    class OutageBackend:
        async def acquire(self, thread_id, token, ttl_seconds):
            return True

        async def renew(self, thread_id, token, ttl_seconds):
            raise RedisConnectionError("redis temporarily unreachable")

        async def release(self, thread_id, token):
            return None

    gate = RunGate(OutageBackend(), ttl_seconds=0.15, renew_interval_seconds=0.04)
    async with gate.reserve(uuid4()) as lease:
        assert lease.is_valid
        await asyncio.wait_for(lease.lost.wait(), timeout=0.5)
        assert not lease.is_valid


@pytest.mark.asyncio
async def test_p2_2_recover_stale_running_skips_active_threads(monkeypatch):
    """活跃长对话仍持有锁时不被误回收，已失联运行尝试正常回收为 error。"""
    from app.modules.runs import repository as runs_repo

    active_tid, orphan_tid = uuid4(), uuid4()
    active_attempt, orphan_attempt = uuid4(), uuid4()
    updated_ids: list[object] = []

    class FakeSession:
        def __init__(self, phase: str) -> None:
            self._phase = phase

        async def execute(self, stmt):
            if self._phase == "select":
                return SimpleNamespace(all=lambda: [(active_attempt, active_tid), (orphan_attempt, orphan_tid)])
            compiled = stmt.compile()
            for val in compiled.params.values():
                if isinstance(val, (list, tuple)):
                    updated_ids.extend(val)
            return SimpleNamespace(all=lambda: [(orphan_attempt,)])

        async def commit(self):
            return None

    phases = iter(["select", "update"])

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession(next(phases))

    monkeypatch.setattr(runs_repo, "open_session", fake_open_session)

    async def is_active(tid):
        return tid == active_tid

    recovered = await RunAttemptRepository().recover_stale_running(
        older_than=timedelta(minutes=30),
        is_thread_active=is_active,
    )
    assert recovered == 1
    assert orphan_attempt in updated_ids
    assert active_attempt not in updated_ids


@pytest.mark.asyncio
async def test_p2_3_hitl_resume_validates_reply_model_inside_lock(monkeypatch):
    """HITL 恢复前在锁内校验原回复模型；模型停用时拒绝恢复并保留中断，恢复模型后可正常提交。"""
    from app.modules.runs import service as runs_service

    tid = uuid4()
    thread = SimpleNamespace(id=tid, user_id=7, title_source="user")
    pending = SimpleNamespace(interrupt_id="int-1")
    checkpoint = RunCheckpoint(
        pending_interrupt=pending,  # type: ignore[arg-type]
        original_context={"kb_ids": [], "models": {}, "default_models": {"normal": "model-a"}},
        response_branch="normal",
    )

    touched = False

    class FakeThreadService:
        async def require_owned(self, user_id, thread_id):
            return thread

        async def touch_thread(self, target):
            nonlocal touched
            touched = True

    class FakeExecution:
        graph_version = "orchestrator-3"

        async def checkpoint(self, thread_id):
            return checkpoint

    class FakeCatalog:
        def __init__(self, models: list[str]) -> None:
            self._models = models

        def list_models(self):
            return list(self._models)

        def resolve_role(self, role):
            return "model-a"

    current_catalog = FakeCatalog([])

    async def fake_get_user_catalog(_user_id: int):
        return current_catalog

    monkeypatch.setattr(runs_service, "get_user_catalog", fake_get_user_catalog)

    gate = RunGate()
    service = ChatService(FakeThreadService(), FakeExecution(), gate)  # type: ignore[arg-type]
    req = ChatResumeRequest(thread_id=tid, interrupt_id="int-1", decision={"action": "approve"})

    # 1. 回复模型停用时直接 409 拒绝且不 touch_thread
    with pytest.raises(ApplicationError) as exc:
        async with service.prepare_run(7, req):
            pass
    assert exc.value.status_code == 409
    assert exc.value.code == "MODEL_ROLE_UNAVAILABLE"
    assert touched is False

    # 2. 恢复模型后原中断可正常进入执行
    current_catalog = FakeCatalog(["model-a"])
    async with service.prepare_run(7, req) as (_exec, owned, prepared):
        assert owned is thread
        assert prepared.default_models == {"normal": "model-a"}
    assert touched is True


@pytest.mark.asyncio
async def test_p1_1_stream_run_aborts_on_lost_lease():
    """流式执行中租约失效时，旧流立即停止继续产出并记录 error 终态。"""
    tid = uuid4()
    thread = SimpleNamespace(id=tid, user_id=1, title_source="user")
    finished_statuses: list[str] = []

    class FakeAttempts:
        async def start(self, *args, **kwargs):
            return None

        async def finish(self, run_id, status):
            finished_statuses.append(status)

    class FakeExecution:
        graph_version = "orchestrator-3"

        async def events(self, **kwargs):
            yield RunEvent("run_start", {"run_id": kwargs["run_id"], "thread_id": str(tid)})
            yield RunEvent("token", {"run_id": kwargs["run_id"], "message_id": "m1", "content": "hi"})
            yield RunEvent("done", {"run_id": kwargs["run_id"], "status": "completed"})

    gate = RunGate()
    service = ChatService(AsyncMock(), FakeExecution(), gate, attempts=FakeAttempts())  # type: ignore[arg-type]

    async with gate.reserve(tid) as lease:
        lease.mark_lost("锁已被新请求接管")
        req = SimpleNamespace(thread_id=tid, message="hello", kb_ids=[], models={}, default_models=None)
        emitted = [ev async for ev in service.stream_run(FakeExecution(), thread, req, lease=lease)]  # type: ignore[arg-type]

    assert [e.event for e in emitted] == ["error", "done"]
    assert emitted[0].data["code"] == "RUN_LEASE_LOST"
    assert emitted[1].data["status"] == "error"
    assert finished_statuses == ["error"]


@pytest.mark.asyncio
async def test_a4_adapt_document_parser_supports_standard_and_kwargs_and_legacy():
    """验证 A-4：标准协议函数、**kwargs 包装函数与旧 2 参函数均能正确适配。"""
    from app.modules.knowledge.ingestion.adapters import adapt_document_parser

    received: list[tuple[str, str | None]] = []

    async def standard_parser(file_path: Path, *, checkpoint, mineru_token: str | None = None) -> str:
        received.append(("standard", mineru_token))
        return "ok"

    async def kwargs_parser(file_path: Path, **kwargs) -> str:
        received.append(("kwargs", kwargs.get("mineru_token")))
        return "ok"

    async def legacy_parser(file_path: Path, *, checkpoint) -> str:
        received.append(("legacy", None))
        return "ok"

    for fn in (standard_parser, kwargs_parser, legacy_parser):
        adapted = adapt_document_parser(fn)
        assert await adapted(Path("a.pdf"), checkpoint=object(), mineru_token="tok-123") == "ok"

    assert received == [
        ("standard", "tok-123"),
        ("kwargs", "tok-123"),
        ("legacy", None),
    ]


@pytest.mark.asyncio
async def test_p1_3_delete_vectors_cleans_all_old_and_new_generations_and_retries(monkeypatch):
    """验证 P1-3：换代后删除覆盖新旧全部 Milvus 集合；模型不可用仍可清理；单代失败中止并支持安全重试。"""
    import sys
    import types

    if "mineru" not in sys.modules:
        fake_mineru = types.ModuleType("mineru")
        fake_mineru.MinerU = object
        fake_mineru.PageLimitError = RuntimeError
        sys.modules["mineru"] = fake_mineru

    from app.infra.llm.registry import ModelNotFoundError
    from app.infra.milvus import collection_name_for_model
    from app.modules.knowledge import service as kb_service
    from app.modules.knowledge import vector_cleanup

    old_cid, new_cid = uuid4(), uuid4()
    old_col = collection_name_for_model("embed-1", str(old_cid))
    new_col = collection_name_for_model("embed-1", str(new_cid))
    deleted: list[tuple[str, str]] = []
    fail_once = True

    async def fake_delete_collection(collection_name: str, expr: str) -> None:
        nonlocal fail_once
        if fail_once and collection_name == new_col:
            fail_once = False
            raise RuntimeError("milvus transient error")
        deleted.append((collection_name, expr))

    async def fake_catalog(_user_id: int):
        class MissingCatalog:
            def embedding_index_key(self, _model_name: str) -> str:
                raise ModelNotFoundError("model connection changed or disabled")
        return MissingCatalog()

    monkeypatch.setattr(vector_cleanup, "delete_vectors_for_collection", fake_delete_collection)
    monkeypatch.setattr(vector_cleanup, "get_user_catalog", fake_catalog)

    doc_expr = 'doc_id == "doc-1"'
    # 首次删除遇 Milvus 瞬断：返回 503 中止，保留 PG 记录以便重试
    with pytest.raises(ApplicationError) as exc:
        await kb_service.KnowledgeService._delete_vectors_before_pg(
            1, "embed-1", doc_expr, resource="文档", resource_id="doc-1",
            generations=[("embed-1", old_cid), ("embed-1", new_cid)],
        )
    assert exc.value.status_code == 503
    assert exc.value.code == "VECTOR_STORE_UNAVAILABLE"

    # 重试后新旧两代均被按精确 doc_id 表达式清理，不误删其他文档
    deleted.clear()
    await kb_service.KnowledgeService._delete_vectors_before_pg(
        1, "embed-1", doc_expr, resource="文档", resource_id="doc-1",
        generations=[("embed-1", old_cid), ("embed-1", new_cid)],
    )
    assert deleted == [(old_col, doc_expr), (new_col, doc_expr)]
