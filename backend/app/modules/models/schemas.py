# 结构化模型目录响应，为前端提供静态可验证的字段名、角色、默认值和候选模型。

from typing import Literal

from pydantic import BaseModel, Field

from app.infra.llm.roles import ModelRoleOptions


class AgentMetaItem(BaseModel):
    """前端 Agent 选择器展示的单个 Agent 元信息"""

    agent_id: str
    name: str
    description: str
    tier: Literal["orchestrator", "specialist"] = "specialist"
    capabilities: list[str] = Field(default_factory=list)


class ModelMetaResponse(BaseModel):
    """已加载可用模型与内部职能绑定概览"""

    loaded_models: list[str] = Field(default_factory=list)
    roles: dict[str, str] = Field(default_factory=dict)
    role_options: list[ModelRoleOptions] = Field(default_factory=list)
