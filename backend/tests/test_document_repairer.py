"""验证文档解析后 LLM 修复与优化层：分段保护代码块、独立职责优先与回退、控制台提示词覆盖及防截断护栏。"""

from __future__ import annotations

from contextlib import asynccontextmanager
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from app.infra.llm import ModelNotFoundError
from app.infra.llm.roles import ROLE_SPECS
from app.modules.knowledge.ingestion import repairer


def test_document_repair_role_registered_under_knowledge_group() -> None:
    spec = ROLE_SPECS["document_repair"]
    assert spec.kind == "chat"
    assert spec.group == "knowledge"
    assert spec.label == "解析修复优化"


def test_split_repair_segments_preserves_fenced_code_blocks() -> None:
    code_block = "```python\n" + "\n".join(f"x_{i} = {i}" for i in range(20)) + "\n```"
    doc = f"# 第一章\n\n第一段正文内容。\n\n{code_block}\n\n# 第二章\n\n第二段正文内容。"
    segments = repairer.split_repair_segments(doc, max_chars=80)
    assert len(segments) >= 2
    assert any(code_block in seg for seg in segments)
    assert "".join(seg for seg in segments).count("```python") == 1


@pytest.mark.asyncio
async def test_repair_prefers_document_repair_role_and_uses_prompt_override(monkeypatch: pytest.MonkeyPatch) -> None:
    requested_roles: list[str] = []
    recorded_messages: list[list[object]] = []

    fake_model = SimpleNamespace(
        ainvoke=AsyncMock(
            side_effect=lambda msgs: (
                recorded_messages.append(msgs) or SimpleNamespace(content="```markdown\n# 修复后的标题\n\n干净正文。\n```")
            ),
        ),
    )

    def fake_get_role_model(role: str, **_kwargs):
        requested_roles.append(role)
        return fake_model

    @asynccontextmanager
    async def fake_open_session():
        yield object()

    async def fake_overrides(_session):
        return {"document_repair": "自定义文档修复提示词"}

    monkeypatch.setattr(repairer, "get_role_model", fake_get_role_model)
    monkeypatch.setattr(repairer, "open_session", fake_open_session)
    monkeypatch.setattr(repairer, "get_system_prompt_overrides", fake_overrides)

    result = await repairer.repair_parsed_markdown(Path("sample.txt"), "原始\n断句正文。", user_id=7)
    assert requested_roles == ["document_repair"]
    assert result == "# 修复后的标题\n\n干净正文。"
    assert recorded_messages[0][0].content == "自定义文档修复提示词"


@pytest.mark.asyncio
async def test_repair_falls_back_to_router_and_guards_against_truncation(monkeypatch: pytest.MonkeyPatch) -> None:
    requested_roles: list[str] = []

    fake_model = SimpleNamespace(
        ainvoke=AsyncMock(return_value=SimpleNamespace(content="太短了")),
    )

    def fake_get_role_model(role: str, **_kwargs):
        requested_roles.append(role)
        if role == "document_repair":
            raise ModelNotFoundError("未绑定 document_repair")
        return fake_model

    @asynccontextmanager
    async def fake_open_session():
        yield object()

    async def fake_overrides(_session):
        return {}

    monkeypatch.setattr(repairer, "get_role_model", fake_get_role_model)
    monkeypatch.setattr(repairer, "open_session", fake_open_session)
    monkeypatch.setattr(repairer, "get_system_prompt_overrides", fake_overrides)

    original = "这是一段超过一百二十字的长文档解析原文。" * 10
    result = await repairer.repair_parsed_markdown(Path("report.pdf"), original, user_id=3)
    assert requested_roles == ["document_repair", "router"]
    # 模型异常截断触发安全护栏，应保留原文不丢数据。
    assert result == original
