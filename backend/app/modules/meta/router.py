from fastapi import APIRouter, Depends, Request

from app.infra.llm import model_registry
from app.infra.llm.roles import list_model_role_options
from app.modules.auth.deps import get_current_user
from app.modules.auth.models import User

from .schemas import AgentMetaItem, ModelMetaResponse

router = APIRouter(prefix="/api/meta", tags=["元数据"])


@router.get("/agents", response_model=list[AgentMetaItem], summary="获取已注册可用 Agent 列表")
async def list_agents(
    request: Request,
    _: User = Depends(get_current_user),
) -> list[AgentMetaItem]:
    specs = request.app.state.agent_registry.list_specs()
    return [
        AgentMetaItem(
            agent_id=spec.agent_id,
            name=spec.name,
            description=spec.description,
            tier=spec.tier,
            capabilities=list(spec.capabilities),
        )
        for spec in specs
    ]


@router.get("/models", response_model=ModelMetaResponse, summary="获取已加载模型与角色绑定信息")
async def list_models(
    _: User = Depends(get_current_user),
) -> ModelMetaResponse:
    return ModelMetaResponse(
        loaded_models=model_registry.list_models(),
        roles=model_registry.list_roles(),
        role_options=list_model_role_options(),
    )
