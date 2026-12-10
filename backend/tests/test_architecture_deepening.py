"""B1 / B2 / B3 架构深化重构单元测试。

覆盖范围：
- B1: VoiceTurnPipeline（内存假 VoiceTransportAdapter 测断句、并发乱序合成保序输出、合规拦截级联取消）、
      DashScopeTtsAdapter 与 TtsFallbackChain 统一抽象；
- B2: 纯化后的 GraphEventTranslator（无 DB 写、无后台 task、结构化 RunExecutionSummary）、
      RunQuotaObserver（结构化分支归属、token 估算记账、403 免费额度耗尽熔断）、
      PreparedRun 不可变值对象；
- B3: ModelReferenceGuard 插件化与 catalog_mutation 上下文管理器、
      _ModalStore 与 Reranker Protocol seam、
      HybridParentRetriever 零 monkeypatch 构造注入（多库配置合并、精排失败降级）。
"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager
from dataclasses import FrozenInstanceError
from types import SimpleNamespace
from typing import Any
from unittest.mock import AsyncMock, MagicMock
from uuid import UUID, uuid4

from langchain_core.documents import Document
from langchain_core.messages import AIMessage, AIMessageChunk, ToolMessage
import pytest

from app.core.exceptions import ConflictError
from app.infra.llm.registry import ModelRegistry
from app.infra.llm.rerank import DashScopeReranker, Reranker, RerankItem
from app.infra.speech.providers.base import (
    SpeechEmptyAudioError,
    SpeechProviderError,
    TtsFallbackChain,
    TtsRequest,
)
from app.infra.speech.providers.dashscope_tts import DashScopeTtsAdapter
from app.modules.knowledge.retrieval.repository import RetrievedParent
from app.modules.knowledge.retrieval.retriever import HybridParentRetriever
from app.modules.models.service import ModelCatalogService
from app.modules.runs.engine.stream import GraphEventTranslator, GraphStreamTranslator, RunExecutionSummary
from app.modules.runs.events import RunEvent
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.service import PreparedRun, RunQuotaObserver
from app.modules.voice.pipeline import (
    FastSentenceSplitter,
    StandardSentenceSplitter,
    VoiceTurnInput,
    VoiceTurnPipeline,
)


# ---------------------------------------------------------------------------
# B1: VoiceTurnPipeline + DashScopeTtsAdapter / TtsFallbackChain
# ---------------------------------------------------------------------------


class _FakeVoiceTransportAdapter:
    """内存假 VoiceTransportAdapter，完整记录流水线回调时序。"""

    def __init__(self) -> None:
        self.transcripts: list[str] = []
        self.chat_events: list[tuple[str, dict[str, Any]]] = []
        self.audio_frames: list[tuple[int, str, bytes]] = []
        self.audio_errors: list[tuple[int, str]] = []
        self.audio_aborts: int = 0
        self.compliance_violations: list[dict[str, Any]] = []
        self.errors: list[tuple[str, str]] = []
        self.done_calls: list[tuple[str, dict[str, Any] | None]] = []

    async def on_transcript(self, text: str) -> None:
        self.transcripts.append(text)

    async def on_chat_event(self, event: str, data: dict[str, Any]) -> None:
        self.chat_events.append((event, dict(data)))

    async def on_audio_frame(self, seq: int, media_type: str, audio: bytes) -> None:
        self.audio_frames.append((seq, media_type, audio))

    async def on_audio_error(self, seq: int, message: str) -> None:
        self.audio_errors.append((seq, message))

    async def on_audio_abort(self) -> None:
        self.audio_aborts += 1

    async def on_compliance_violation(self, data: dict[str, Any]) -> None:
        self.compliance_violations.append(dict(data))

    async def on_error(self, code: str, message: str) -> None:
        self.errors.append((code, message))

    async def on_done(self, status: str, payload: dict[str, Any] | None = None) -> None:
        self.done_calls.append((status, dict(payload) if payload is not None else None))


def _make_fake_chat_service(stream_fn: Any) -> Any:
    class _FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, user_id: int, req: ChatStreamRequest) -> AsyncGenerator[Any, None]:
            yield SimpleNamespace(user_id=user_id, request=req)

        def stream_run(self, prepared: Any) -> AsyncGenerator[RunEvent, None]:
            return stream_fn(prepared.user_id, prepared.request)

    return _FakeChatService()


@pytest.mark.asyncio
async def test_voice_turn_pipeline_preserves_order_under_out_of_order_tts():
    """并发合成时，即使第 0 句最慢、第 1 句最快，音频帧也必须严格按 seq 顺序发出。"""
    thread_id = uuid4()
    voice_id = uuid4()

    async def _fake_chat_stream(_user_id: int, _req: ChatStreamRequest) -> AsyncGenerator[RunEvent, None]:
        yield RunEvent(event="token", data={"content": "第一句非常长，所以合成会故意延迟一些。"})
        yield RunEvent(event="token", data={"content": "第二句很短很快完成。"})
        yield RunEvent(event="token", data={"content": "第三句中等速度完成。"})
        yield RunEvent(event="done", data={"status": "completed"})

    chat_service = _make_fake_chat_service(_fake_chat_stream)

    delays = [0.06, 0.005, 0.02]
    synthesized_texts: list[str] = []

    async def _fake_preview(_user_id: int, payload: Any) -> tuple[AsyncGenerator[bytes, None], str]:
        idx = len(synthesized_texts)
        synthesized_texts.append(payload.text)
        delay = delays[idx] if idx < len(delays) else 0.0

        async def _chunks() -> AsyncGenerator[bytes, None]:
            await asyncio.sleep(delay)
            yield f"AUDIO-{idx}:{payload.text}".encode("utf-8")

        return _chunks(), "audio/mpeg"

    voice_service = MagicMock()
    voice_service.preview = _fake_preview

    adapter = _FakeVoiceTransportAdapter()
    pipeline = VoiceTurnPipeline(
        voice_service=voice_service,
        chat_service=chat_service,
        splitter_factory=StandardSentenceSplitter,
    )
    turn = VoiceTurnInput(
        user_id=7,
        thread_id=thread_id,
        asr_model_id="",
        voice_id=voice_id,
        system_model_id=None,
        speed=1.0,
        text="请依次朗读三句话",
        max_tts_concurrency=3,
    )

    await pipeline.execute(turn, adapter)

    assert adapter.transcripts == ["请依次朗读三句话"]
    assert len(synthesized_texts) == 3
    seqs = [seq for seq, _mt, _raw in adapter.audio_frames]
    assert seqs == [0, 1, 2]
    assert adapter.audio_frames[0][2].startswith(b"AUDIO-0:")
    assert adapter.audio_frames[1][2].startswith(b"AUDIO-1:")
    assert adapter.audio_frames[2][2].startswith(b"AUDIO-2:")
    assert adapter.done_calls == [("completed", {"status": "completed"})]


@pytest.mark.asyncio
async def test_voice_turn_pipeline_compliance_violation_cancels_inflight_tts():
    """收到 compliance_violation 后应级联取消在途 TTS 任务并发送 audio_abort，不再输出后续音频。"""
    thread_id = uuid4()
    voice_id = uuid4()
    tts_started = asyncio.Event()
    tts_cancelled_flag = False

    async def _fake_chat_stream(_user_id: int, _req: ChatStreamRequest) -> AsyncGenerator[RunEvent, None]:
        yield RunEvent(event="token", data={"content": "这是一句即将被合规拦截的语音内容。"})
        await asyncio.wait_for(tts_started.wait(), timeout=2.0)
        yield RunEvent(event="compliance_violation", data={"reason": "unsafe_content"})
        yield RunEvent(event="token", data={"content": "拦截之后的文本绝不应触发语音合成。"})
        yield RunEvent(event="done", data={"status": "completed"})

    chat_service = _make_fake_chat_service(_fake_chat_stream)

    async def _slow_preview(_user_id: int, _payload: Any) -> tuple[AsyncGenerator[bytes, None], str]:
        async def _chunks() -> AsyncGenerator[bytes, None]:
            nonlocal tts_cancelled_flag
            tts_started.set()
            try:
                await asyncio.sleep(5.0)
                yield b"SHOULD-NOT-EMIT"
            except asyncio.CancelledError:
                tts_cancelled_flag = True
                raise

        return _chunks(), "audio/mpeg"

    voice_service = MagicMock()
    voice_service.preview = _slow_preview

    adapter = _FakeVoiceTransportAdapter()
    pipeline = VoiceTurnPipeline(
        voice_service=voice_service,
        chat_service=chat_service,
        splitter_factory=FastSentenceSplitter,
        stop_on_compliance_violation=True,
    )
    turn = VoiceTurnInput(
        user_id=7,
        thread_id=thread_id,
        asr_model_id="",
        voice_id=voice_id,
        system_model_id=None,
        speed=1.0,
        text="触发合规测试",
    )

    await pipeline.execute(turn, adapter)

    assert tts_cancelled_flag is True
    assert adapter.audio_aborts == 1
    assert adapter.audio_frames == []
    assert adapter.compliance_violations == [{"reason": "unsafe_content"}]
    assert adapter.done_calls == [("completed", None)]


def test_sentence_splitters_strip_code_blocks_and_markdown():
    """StandardSentenceSplitter 与 FastSentenceSplitter 均应剥离代码块与 Markdown 标记。"""
    std = StandardSentenceSplitter()
    chunks = std.feed("先看代码：```python\nprint(1)\n```这是**加粗**的[链接](https://example.com)解释。")
    chunks.extend(std.flush())
    joined = " ".join(chunks)
    assert "代码见文字回复" in joined
    assert "print(1)" not in joined
    assert "**" not in joined
    assert "https://example.com" not in joined

    fast = FastSentenceSplitter()
    first = fast.feed("你好世界，")
    assert first == ["你好世界，"]


@pytest.mark.asyncio
async def test_dashscope_tts_adapter_and_fallback_chain():
    """DashScopeTtsAdapter 与 TtsFallbackChain 应统一支持正常合成、降级切换与空流报错。"""
    completed_chars: list[int] = []

    class _OkProvider:
        async def synthesize(self, model: str, voice: str | None, text: str, *, speed: float = 1.0) -> AsyncGenerator[bytes, None]:
            yield b"chunk-1"
            yield b"chunk-2"

    async def _on_complete(count: int) -> None:
        completed_chars.append(count)

    adapter = DashScopeTtsAdapter(
        _OkProvider(),  # type: ignore[arg-type]
        model="qwen3-tts-flash",
        voice="Cherry",
        on_complete=_on_complete,
    )
    chain = TtsFallbackChain([adapter])
    result = await chain.synthesize(TtsRequest(text="测试", speed=1.0))
    collected = [part async for part in result.stream]
    assert collected == [b"chunk-1", b"chunk-2"]
    assert result.media_type == "audio/mpeg"
    assert completed_chars == [2]

    # 空音频流应抛出 SpeechEmptyAudioError
    class _EmptyProvider:
        async def synthesize(self, model: str, voice: str | None, text: str, *, speed: float = 1.0) -> AsyncGenerator[bytes, None]:
            if False:
                yield b""

    empty_adapter = DashScopeTtsAdapter(_EmptyProvider(), model="qwen3-tts-flash")  # type: ignore[arg-type]
    empty_chain = TtsFallbackChain([empty_adapter])
    with pytest.raises(SpeechEmptyAudioError):
        await empty_chain.synthesize(TtsRequest(text="空流"))

    # 主引擎失败时自动降级到备用引擎
    class _FailingProvider:
        async def synthesize(self, model: str, voice: str | None, text: str, *, speed: float = 1.0) -> AsyncGenerator[bytes, None]:
            raise SpeechProviderError("dashscope", "503 upstream down")
            yield b""

    failing = DashScopeTtsAdapter(_FailingProvider(), model="m1")  # type: ignore[arg-type]
    fallback_chain = TtsFallbackChain([failing, adapter])
    fb_result = await fallback_chain.synthesize(TtsRequest(text="降级"))
    assert [part async for part in fb_result.stream] == [b"chunk-1", b"chunk-2"]


# ---------------------------------------------------------------------------
# B2: Pure GraphEventTranslator + RunQuotaObserver + PreparedRun
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_pure_graph_event_translator_produces_summary_without_side_effects(monkeypatch):
    """纯化后的 GraphEventTranslator 不应创建后台任务或执行写库，且准确产出 RunExecutionSummary。"""
    assert GraphStreamTranslator is GraphEventTranslator

    created_tasks: list[Any] = []
    orig_create_task = asyncio.create_task

    def _spy_create_task(*args: Any, **kwargs: Any) -> Any:
        created_tasks.append(args)
        return orig_create_task(*args, **kwargs)

    monkeypatch.setattr(asyncio, "create_task", _spy_create_task)

    thread_id = uuid4()

    class _FakeGraph:
        async def astream(self, *_args: Any, **_kwargs: Any) -> AsyncGenerator[tuple[Any, str, Any], None]:
            yield ((), "updates", {"route_node": {"response_branch": "normal"}})
            yield (
                ("normal:1",),
                "messages",
                (
                    AIMessageChunk(content="这是", additional_kwargs={"reasoning_content": "先分析"}),
                    {"langgraph_node": "model"},
                ),
            )
            yield (
                ("normal:1",),
                "messages",
                (
                    AIMessageChunk(content="回答内容。"),
                    {"langgraph_node": "model"},
                ),
            )
            yield (
                ("normal:1",),
                "updates",
                {
                    "tools": {
                        "messages": [
                            ToolMessage(
                                content="检索命中的文档证据",
                                name="search_knowledge_base",
                                tool_call_id="tc_1",
                            )
                        ]
                    }
                },
            )

        async def aget_state(self, *_args: Any, **_kwargs: Any) -> Any:
            return SimpleNamespace(
                values={
                    "response_branch": "normal",
                    "messages": [AIMessage(id="msg-final-42", content="这是回答内容。")],
                },
                interrupts=[],
                next=(),
            )

    translator = GraphEventTranslator(run_id="run-pure-1", thread_id=thread_id)

    events = [
        ev
        async for ev in translator.stream(
            graph=_FakeGraph(),  # type: ignore[arg-type]
            graph_input={"messages": []},
            config={"configurable": {"thread_id": str(thread_id)}},
            context=SimpleNamespace(),  # type: ignore[arg-type]
        )
    ]
    summary = translator.summary

    assert created_tasks == []
    assert isinstance(summary, RunExecutionSummary)
    assert summary.status == "completed"
    assert summary.response_branch == "normal"
    assert summary.final_message_id == "msg-final-42"
    assert summary.reply_text == "这是回答内容。"
    assert summary.reasoning_text == "先分析"
    assert summary.tool_contexts == (("search_knowledge_base", "检索命中的文档证据"),)
    assert any(ev.event == "done" and ev.data.get("status") == "completed" for ev in events)


@pytest.mark.asyncio
async def test_run_quota_observer_tracks_branch_usage_and_403_exhaustion(monkeypatch):
    """RunQuotaObserver 应基于结构化分支决定记账角色，并在 403 耗尽时仅熔断一次。"""
    recorded_usage: list[tuple[int, str, int]] = []
    marked_exhausted: list[tuple[int, str]] = []

    async def _fake_record(*, user_id: int, model_ref: str, amount: int) -> None:
        recorded_usage.append((user_id, model_ref, amount))

    async def _fake_exhausted(*, user_id: int, model_ref: str) -> None:
        marked_exhausted.append((user_id, model_ref))

    monkeypatch.setattr("app.modules.runs.service.record_model_quota_usage", _fake_record)
    monkeypatch.setattr("app.modules.runs.service.mark_model_quota_exhausted", _fake_exhausted)

    req = ChatStreamRequest(
        thread_id=uuid4(),
        message="你好，帮我解释一下量子力学",
        models={"router": "m-router", "chitchat": "m-chitchat", "normal": "m-normal"},
    )
    observer = RunQuotaObserver(user_id=9, request=req)
    assert observer.active_role == "router"

    # 不依赖 node_start 名称前缀，通过结构化 state_update / summary 切换分支
    observer.observe_event(RunEvent(event="node_start", data={"node": "chitchat.model"}))
    assert observer.active_role == "router"

    observer.observe_event(RunEvent(event="state_update", data={"values": {"response_branch": "chitchat"}}))
    assert observer.active_role == "chitchat"

    observer.observe_event(RunEvent(event="token", data={"content": "量子力学描述微观粒子行为。"}))
    await observer.flush_usage()
    assert len(recorded_usage) == 1
    assert recorded_usage[0][0] == 9
    assert recorded_usage[0][1] == "m-chitchat"
    assert recorded_usage[0][2] > 0

    # 403 免费额度耗尽事件应触发一次熔断，重复调用幂等
    err_ev = RunEvent(event="error", data={"code": "MODEL_QUOTA_EXHAUSTED", "message": "AllocationQuota.FreeTierOnly"})
    await observer.handle_error_event(err_ev)
    await observer.handle_error_event(err_ev)
    assert marked_exhausted == [(9, "m-chitchat")]


def test_prepared_run_is_immutable_and_unpackable():
    """PreparedRun 不可变且兼容旧的 3 元组解包约定。"""
    prepared = PreparedRun(
        execution=MagicMock(),
        thread=MagicMock(),
        request=MagicMock(),
        lease=MagicMock(),
    )
    execution, thread, request = prepared
    assert execution is prepared.execution
    assert thread is prepared.thread
    assert request is prepared.request
    with pytest.raises(FrozenInstanceError):
        prepared.lease = MagicMock()  # type: ignore[misc]


# ---------------------------------------------------------------------------
# B3: ModelReferenceGuard + catalog_mutation + _ModalStore/Reranker + HybridParentRetriever DI
# ---------------------------------------------------------------------------


class _CustomReferenceGuard:
    """自定义插件守卫，验证 ModelCatalogService 无需修改主逻辑即可接入新领域守卫。"""

    def __init__(self, blocked: list[str]) -> None:
        self._blocked = blocked
        self.cleared: list[tuple[int, list[str]]] = []

    @property
    def name(self) -> str:
        return "roles"

    async def find_references(self, user_id: int, model_ids: Any) -> list[str]:
        return list(self._blocked)

    async def clear_references(self, user_id: int, model_ids: Any) -> None:
        self.cleared.append((user_id, list(model_ids)))


@pytest.mark.asyncio
async def test_model_catalog_service_uses_injected_reference_guards_and_catalog_mutation(monkeypatch):
    """验证 ModelReferenceGuard 插件化校验/清理与 catalog_mutation 锁/版本号/配额缓存清理。"""
    deleted_keys: list[str] = []

    async def _fake_cache_delete(*keys: str) -> None:
        deleted_keys.extend(keys)

    monkeypatch.setattr("app.modules.models.service.cache_delete", _fake_cache_delete)
    monkeypatch.setattr("app.modules.models.service.model_registry.install", MagicMock())

    session = MagicMock()
    session.flush = AsyncMock()
    session.commit = AsyncMock()
    guard = _CustomReferenceGuard(blocked=["normal"])
    svc = ModelCatalogService(session, reference_guards=[guard])
    svc.repo = MagicMock()
    revision = SimpleNamespace(user_id=11)
    svc.repo.revision = AsyncMock(return_value=revision)
    svc.repo.models = AsyncMock(return_value=[])
    svc.repo.roles = AsyncMock(return_value=[])
    svc.repo.platforms = AsyncMock(return_value=[])
    svc.repo.notify_change = AsyncMock(return_value=5)

    # 未强删时，自定义守卫返回引用会触发 ConflictError(MODEL_IN_USE)
    with pytest.raises(ConflictError) as exc_info:
        await svc._check_unused(["m1"], 11)
    assert exc_info.value.code == "MODEL_IN_USE"

    # 强制清理时通过守卫插件执行 clear_references
    await svc._cleanup_references(11, ["m1"], [])
    assert guard.cleared == [(11, ["m1"])]

    # catalog_mutation 统一收口：行锁 -> 提交刷新版本号 -> 清理平台配额 Redis 缓存
    platform_id = uuid4()
    user = SimpleNamespace(id=11)
    async with svc.catalog_mutation(user) as dirty_platforms:  # type: ignore[arg-type]
        dirty_platforms.add(platform_id)

    svc.repo.revision.assert_awaited_once_with(11, writable=True)
    svc.repo.notify_change.assert_awaited_once_with(revision)
    session.commit.assert_awaited_once()
    assert len(deleted_keys) == 1
    assert str(platform_id) in deleted_keys[0]


@pytest.mark.asyncio
async def test_model_registry_modal_store_and_reranker_protocol():
    """验证 _ModalStore 泛型缓存与 Reranker Protocol seam 的注册、命中与清理。"""
    class _FakeReranker:
        async def rerank(
            self,
            *,
            query: str,
            documents: list[str],
            top_n: int | None = None,
        ) -> list[RerankItem]:
            limit = top_n if top_n is not None else len(documents)
            return [RerankItem(index=idx, relevance_score=1.0 - idx * 0.1) for idx in range(min(limit, len(documents)))]

        async def aclose(self) -> None:
            return None

    fake = _FakeReranker()
    assert isinstance(fake, Reranker)
    assert isinstance(
        DashScopeReranker(model_name="gte-rerank-v2", api_key="k", base_url="https://example.com"),
        Reranker,
    )

    reg = ModelRegistry()
    reg.register_reranker("custom-rerank", fake)
    assert reg.get_reranker("custom-rerank") is fake
    assert reg.list_rerankers() == ["custom-rerank"]
    res = await reg.get_reranker("custom-rerank").rerank(query="q", documents=["a", "b"], top_n=1)
    assert res == [RerankItem(index=0, relevance_score=1.0)]

    reg.clear()
    assert reg.list_rerankers() == []


@pytest.mark.asyncio
async def test_hybrid_parent_retriever_zero_monkeypatch_di_multi_kb_merge_and_rerank_fallback():
    """零 monkeypatch 构造注入测试：多库配置确定性合并 + 精排失败优雅降级为召回序。"""
    kb1, kb2 = uuid4(), uuid4()
    doc1, doc2 = uuid4(), uuid4()
    p1_id, p2_id = uuid4(), uuid4()

    class _FakeParentRepo:
        async def fetch_scoped_configs(self, user_id: int, kb_ids: list[UUID] | None) -> list[Any]:
            # 故意以与 kb_ids 相反的顺序返回，验证确定性排序合并
            return [
                SimpleNamespace(
                    kb_id=kb2,
                    embedding_model="emb-shared",
                    config={"top_k": 8, "hybrid_bm25": True, "rerank_enabled": True, "rerank_model": "rerank-b"},
                ),
                SimpleNamespace(
                    kb_id=kb1,
                    embedding_model="emb-shared",
                    config={"top_k": 2, "hybrid_bm25": False, "rerank_enabled": False},
                ),
            ]

        async def fetch_enabled_isolated(
            self, user_id: int, parent_ids: list[UUID],
        ) -> list[RetrievedParent]:
            mapping = {
                p1_id: RetrievedParent(
                    id=p1_id,
                    kb_id=kb1,
                    doc_id=doc1,
                    file_name="doc1.md",
                    section_path="第一章",
                    content="父块一内容",
                ),
                p2_id: RetrievedParent(
                    id=p2_id,
                    kb_id=kb2,
                    doc_id=doc2,
                    file_name="doc2.md",
                    section_path="第二章",
                    content="父块二内容",
                ),
            }
            return [mapping[pid] for pid in parent_ids if pid in mapping]

    captured_search_calls: list[dict[str, Any]] = []

    class _FakeVectorStore:
        async def search(
            self, *, query: str, expr: str, fetch_k: int, hybrid_bm25: bool,
        ) -> list[tuple[Document, float]]:
            captured_search_calls.append({"query": query, "fetch_k": fetch_k, "expr": expr, "hybrid_bm25": hybrid_bm25})
            return [
                (Document(page_content="c1", metadata={"parent_id": str(p1_id), "kb_id": str(kb1), "doc_id": str(doc1)}), 0.9),
                (Document(page_content="c2", metadata={"parent_id": str(p2_id), "kb_id": str(kb2), "doc_id": str(doc2)}), 0.7),
            ]

    reranker_calls: list[tuple[int, str | None]] = []

    class _FailingReranker:
        async def rerank(
            self, *, query: str, documents: list[str], top_n: int | None = None,
        ) -> list[RerankItem]:
            raise RuntimeError("rerank upstream timeout")

        async def aclose(self) -> None:
            return None

    async def _fake_catalog_loader(_user_id: int) -> Any:
        return SimpleNamespace(embedding_index_key=lambda _model: "gen-key-1")

    async def _fake_vector_store_factory(model: str, *, catalog: Any) -> Any:
        assert model == "emb-shared"
        assert catalog.embedding_index_key(model) == "gen-key-1"
        return _FakeVectorStore()

    def _fake_reranker_factory(user_id: int, model: str | None) -> Reranker:
        reranker_calls.append((user_id, model))
        return _FailingReranker()

    retriever = HybridParentRetriever(
        parent_repo=_FakeParentRepo(),  # type: ignore[arg-type]
        catalog_loader=_fake_catalog_loader,
        vector_store_factory=_fake_vector_store_factory,
        reranker_factory=_fake_reranker_factory,
    )

    chunks = await retriever.retrieve(user_id=42, query="测试多库合并与降级", kb_ids=[kb1, kb2])

    # kb1 为首位主库 -> top_k=2；kb2 开启 hybrid_bm25 & rerank_enabled("rerank-b") -> 合并开启
    assert len(captured_search_calls) == 1
    assert captured_search_calls[0]["hybrid_bm25"] is True
    assert reranker_calls == [(42, "rerank-b")]

    # 精排异常后平滑降级为召回顺序，不抛错且保留全部命中父块
    assert [c.parent_id for c in chunks] == [p1_id, p2_id]
    assert chunks[0].content == "父块一内容"
    assert chunks[1].content == "父块二内容"
