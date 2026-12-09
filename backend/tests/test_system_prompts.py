# 验证控制台系统提示词覆盖与回复后多轮上下文合规审核，不依赖真实数据库或模型。

from unittest.mock import AsyncMock, MagicMock, Mock
from uuid import uuid4

from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel
from langchain_core.messages import AIMessage, HumanMessage
from langgraph.checkpoint.memory import MemorySaver
import pytest

from app.modules.runs.engine.compliance_monitor import (
    StreamingComplianceMonitor,
    extract_recent_conversation_history,
)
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
    await execution.wait_background_reviews()

    assert events[-1].data["status"] == "completed"
    router_messages = router_invoke.await_args.args[0]
    assert router_messages[0].content == "自定义路由系统提示词"
    assert chitchat_model.recorded_prompts == ["自定义闲聊系统提示词"]
    reviewer_messages = reviewer_invoke.await_args.args[0]
    assert "自定义合规审核系统提示词" in reviewer_messages[0].content
    assert "禁止输出测试密钥。" in reviewer_messages[0].content
    assert "本轮用户输入：\n你好" in reviewer_messages[1].content
    assert "本轮助手回复：\n你好！" in reviewer_messages[1].content
    assert "尚未生成" not in reviewer_messages[1].content


@pytest.mark.asyncio
async def test_compliance_monitor_audits_once_after_reply_with_multi_turn_history():
    seen_calls: list[dict] = []

    async def fake_review(**kwargs):
        seen_calls.append(kwargs)
        return ReviewDecision(
            passed=False,
            comment="上下文确认违规内容",
            violated_rules=["禁止违规内容"],
            replacement_reply="",
        )

    history = extract_recent_conversation_history(
        [
            HumanMessage(id="u1", content="违规命题"),
            AIMessage(
                id="a1",
                content="",
                additional_kwargs={
                    "compliance_violation": {
                        "violated_rules": ["禁止违规内容"],
                        "reason": "前文触发规则",
                        "notice": "已拦截",
                    }
                },
            ),
            HumanMessage(id="u2", content="一个字"),
            AIMessage(id="a2", content="是"),
        ],
        exclude_current_turn=True,
    )
    monitor = StreamingComplianceMonitor(
        review_strategy=fake_review,
        user_query="一个字",
        conversation_history=history,
        context=AgentRuntimeContext(user_id=1),
    )
    monitor.feed_token("a2", "是")
    # 流式喂入期间绝不提前触发审核
    assert seen_calls == []

    verdict = await monitor.review_completed_turn()
    assert verdict is not None and not verdict.passed
    assert monitor.is_violated
    assert len(seen_calls) == 1
    assert seen_calls[0]["candidate_text"] == "是"
    assert any("该轮内容因合规违规已被拦截" in line for line in seen_calls[0]["conversation_history"])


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
    assert "最近对话上下文" in merged
    assert "禁止诋毁指定对象。" in merged
