# 验证控制台系统提示词覆盖、并行合规审核频控、请求即审与过程 Token 即时拦截，不依赖真实数据库或模型。

import asyncio
from unittest.mock import AsyncMock, MagicMock, Mock
from uuid import uuid4

from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel
from langchain_core.messages import AIMessage
from langgraph.checkpoint.memory import MemorySaver
import pytest

from app.modules.runs.engine.compliance_monitor import StreamingComplianceMonitor
from app.modules.runs.engine.execution import RunExecution
from app.modules.runs.engine.graphs.orchestrator import build_main_graph
from app.modules.runs.engine.model_strategies import ModelIntentStrategy, ModelReviewStrategy
from app.modules.runs.engine.prompts import build_reviewer_system_prompt
from app.modules.runs.engine.schemas import ReviewDecision, RouteDecision
from app.modules.runs.engine.state import AgentRuntimeContext
from app.modules.runs.engine.strategies import WorkflowStrategies


class PromptRecordingFakeModel(FakeMessagesListChatModel):
    recorded_prompts: list[str] = []

    def bind_tools(self, tools, **kwargs):
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        if messages:
            self.recorded_prompts.append(str(messages[0].content))
        return super()._generate(messages, stop=stop, run_manager=run_manager, **kwargs)


@pytest.mark.asyncio
async def test_runtime_system_prompt_overrides_propagate_to_router_reply_and_reviewer(tmp_path):
    router_model = MagicMock()
    router_invoke = AsyncMock(return_value=RouteDecision(branch="chitchat", reason="问候"))
    router_model.with_structured_output.return_value.ainvoke = router_invoke

    reviewer_model = MagicMock()
    reviewer_invoke = AsyncMock(return_value=ReviewDecision(passed=True, comment="合规"))
    reviewer_model.with_structured_output.return_value.ainvoke = reviewer_invoke

    chitchat_model = PromptRecordingFakeModel(responses=[AIMessage(content="你好！")], recorded_prompts=[])

    models = {"router": router_model, "chitchat": chitchat_model, "reviewer": reviewer_model}
    resolve = Mock(side_effect=lambda role, _selection: models[role])
    review_strategy = ModelReviewStrategy(resolve, policy_dir=tmp_path)
    strategies = WorkflowStrategies(
        intent=ModelIntentStrategy(resolve),
        reply_model=resolve,
        review=review_strategy,
    )
    execution = RunExecution(
        build_main_graph(MemorySaver(), strategies=strategies),
        review_strategy=review_strategy,
    )

    events = [event async for event in execution.events(
        run_id="prompt-override-test",
        thread_id=uuid4(),
        message="你好",
        context=AgentRuntimeContext(
            user_id=1,
            system_prompts={
                "router": "自定义路由系统提示词",
                "chitchat": "自定义闲聊系统提示词",
                "reviewer": "自定义合规审核系统提示词",
                "reviewer_rules": "禁止输出测试密钥。",
            },
        ),
    )]

    assert events[-1].data["status"] == "completed"
    router_messages = router_invoke.await_args.args[0]
    assert router_messages[0].content == "自定义路由系统提示词"
    assert chitchat_model.recorded_prompts == ["自定义闲聊系统提示词"]
    reviewer_messages = reviewer_invoke.await_args.args[0]
    assert "自定义合规审核系统提示词" in reviewer_messages[0].content
    assert "禁止输出测试密钥。" in reviewer_messages[0].content
    assert "用户输入：" in reviewer_messages[1].content
    assert "助手回复：" in reviewer_messages[1].content


@pytest.mark.asyncio
async def test_compliance_monitor_caps_mid_stream_checks_across_messages():
    calls = 0

    async def fake_review(**_kwargs):
        nonlocal calls
        calls += 1
        return ReviewDecision(passed=True, comment="合规")

    monitor = StreamingComplianceMonitor(
        review_strategy=fake_review,
        user_query="请写长文",
        context=AgentRuntimeContext(user_id=1),
    )
    for idx in range(10):
        # 即使同一轮切换多个 message_id，单轮中途审核总次数也不应重置。
        monitor.feed_token(f"m{idx // 3}", "测试长文内容片段，确保触发增量审核窗口检查。" * 25)
        await asyncio.sleep(0)
    await monitor.finalize_check()
    assert calls <= 6


@pytest.mark.asyncio
async def test_compliance_monitor_intercepts_on_input_and_early_partial_tokens():
    seen_candidates: list[str] = []

    async def fake_review(*, candidate_text: str, **_kwargs):
        seen_candidates.append(candidate_text)
        if "违规片段" in candidate_text:
            return ReviewDecision(
                passed=False,
                comment="过程片段触发规则",
                violated_rules=["禁止违规片段"],
                replacement_reply="",
            )
        return ReviewDecision(passed=True, comment="通过")

    monitor = StreamingComplianceMonitor(
        review_strategy=fake_review,
        user_query="正常提问",
        context=AgentRuntimeContext(user_id=1),
    )
    monitor.start_input_check()
    await asyncio.sleep(0)
    assert not monitor.is_violated
    assert seen_candidates == [""]

    # 过程 Token 达到 40 字并在句末立即触发中途审核并拦截，无需等到完整回复。
    monitor.feed_token("m1", "这是一段用于测试流式过程审核是否会在早期句末就立即触发违规片段拦截的完整中文示例文本。")
    await asyncio.sleep(0)
    assert monitor.is_violated
    assert monitor.violation_event.is_set()
    assert len(seen_candidates) == 2

    # 违规已判定后，finalize_check 直接返回已命中结果，不再重复调用审核模型。
    verdict = await monitor.finalize_check()
    assert verdict is not None and not verdict.passed
    assert len(seen_candidates) == 2


def test_build_reviewer_system_prompt_merges_console_rules_and_policy_files(tmp_path):
    (tmp_path / "01_file.md").write_text("外部文件条款 A。", encoding="utf-8")
    merged = build_reviewer_system_prompt(
        tmp_path,
        base_prompt="自定义基础审核提示词",
        inline_rules="控制台内联条款 B。",
    )
    assert merged.startswith("自定义基础审核提示词")
    assert "控制台内联条款 B。" in merged
    assert "外部文件条款 A。" in merged


def test_default_reviewer_prompt_audits_both_user_input_and_reply(tmp_path):
    merged = build_reviewer_system_prompt(
        tmp_path,
        inline_rules="禁止诋毁指定对象。",
    )
    assert "同时审核本轮用户输入与助手回复" in merged
    assert "禁止诋毁指定对象。" in merged
