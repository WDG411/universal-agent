# 验证控制台系统提示词覆盖、空规则跳过与并行合规审核频控，不依赖真实数据库或模型。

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
from app.modules.runs.engine.prompts import build_reviewer_system_prompt, has_active_review_rules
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


@pytest.mark.asyncio
async def test_compliance_monitor_skips_llm_when_no_rules_configured(tmp_path):
    assert not has_active_review_rules(tmp_path)
    reviewer_model = MagicMock()
    reviewer_invoke = AsyncMock(return_value=ReviewDecision(passed=True, comment="ok"))
    reviewer_model.with_structured_output.return_value.ainvoke = reviewer_invoke
    strategy = ModelReviewStrategy(Mock(return_value=reviewer_model), policy_dir=tmp_path)

    monitor = StreamingComplianceMonitor(
        review_strategy=strategy,
        user_query="请介绍一下 Debian 系统",
        context=AgentRuntimeContext(user_id=1),
    )
    monitor.feed_token("m1", "这是一段很长的正常技术回复。" * 40)
    verdict = await monitor.finalize_check()
    assert verdict is not None and verdict.passed is True
    reviewer_invoke.assert_not_awaited()


@pytest.mark.asyncio
async def test_compliance_monitor_caps_mid_stream_checks():
    calls = 0

    async def fake_review(**_kwargs):
        nonlocal calls
        calls += 1
        return ReviewDecision(passed=True, comment="合规")

    monitor = StreamingComplianceMonitor(
        review_strategy=fake_review,
        user_query="请写长文",
        context=AgentRuntimeContext(user_id=1, system_prompts={"reviewer_rules": "禁止违规。"}),
    )
    for _ in range(10):
        monitor.feed_token("m1", "测试长文内容片段，确保触发增量审核窗口检查。" * 25)
        await asyncio.sleep(0)
    await monitor.finalize_check()
    # 中途最多 3 次 + 收口 1 次，不会每 200 字高频轰炸审核模型。
    assert calls <= 4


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
