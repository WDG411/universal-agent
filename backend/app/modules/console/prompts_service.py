# 控制台系统提示词治理子域服务：管理系统各模型职责提示词与合规条款的查看、热更新与恢复默认。

from datetime import datetime

from app.common.prompts import SYSTEM_PROMPT_BY_KEY, SYSTEM_PROMPT_DEFINITIONS, SystemPromptDefinition
from app.core.exceptions import ApplicationError, NotFoundError
from app.core.logging import get_logger
from app.infra.system_settings import SYSTEM_PROMPTS_KEY
from app.modules.auth.models import User

from .repository import ConsoleRepository, get_system_setting, upsert_system_setting
from .schemas import ResetSystemPromptRequest, SystemPromptItem, UpdateSystemPromptRequest

logger = get_logger(__name__)


def _extract_overrides(raw: object) -> dict[str, str]:
    if not isinstance(raw, dict):
        return {}
    return {
        key: value
        for key, value in raw.items()
        if isinstance(key, str) and isinstance(value, str)
    }


def _to_item(
    definition: SystemPromptDefinition,
    overrides: dict[str, str],
    updated_at: datetime | None,
) -> SystemPromptItem:
    custom = overrides.get(definition.key)
    is_customized = custom is not None
    effective_content = custom if is_customized else definition.default_content
    return SystemPromptItem(
        key=definition.key,
        name=definition.name,
        role=definition.role,
        description=definition.description,
        content=effective_content,
        default_content=definition.default_content,
        is_customized=is_customized,
        allow_empty=definition.allow_empty,
        updated_at=updated_at if is_customized else None,
    )


class ConsolePromptsService:
    """封装模型系统提示词与合规规则条款的查询、保存与恢复默认（持久化至 system.settings 并同步失效 Redis）。"""

    def __init__(self, repo: ConsoleRepository) -> None:
        self.repo = repo

    async def list_prompts(self) -> list[SystemPromptItem]:
        record = await get_system_setting(self.repo.session, SYSTEM_PROMPTS_KEY)
        overrides = _extract_overrides(record.value if record is not None else None)
        updated_at = record.updated_at if record is not None else None
        return [_to_item(definition, overrides, updated_at) for definition in SYSTEM_PROMPT_DEFINITIONS]

    async def update_prompt(self, actor: User, request: UpdateSystemPromptRequest) -> SystemPromptItem:
        definition = SYSTEM_PROMPT_BY_KEY.get(request.key)
        if definition is None:
            raise NotFoundError("系统提示词配置不存在", code="SYSTEM_PROMPT_NOT_FOUND")

        normalized = request.content.strip()
        if not normalized and not definition.allow_empty:
            raise ApplicationError("该提示词不能为空", code="SYSTEM_PROMPT_EMPTY", status_code=422)

        record = await get_system_setting(self.repo.session, SYSTEM_PROMPTS_KEY)
        overrides = _extract_overrides(record.value if record is not None else None)
        if normalized == definition.default_content.strip():
            overrides.pop(definition.key, None)
        else:
            overrides[definition.key] = normalized

        saved = await upsert_system_setting(
            self.repo.session,
            SYSTEM_PROMPTS_KEY,
            overrides,
            updated_by=actor.id,
        )
        logger.info(
            "管理员更新系统提示词",
            actor_id=actor.id,
            prompt_key=definition.key,
            is_customized=definition.key in overrides,
            length=len(normalized),
        )
        return _to_item(definition, overrides, saved.updated_at)

    async def reset_prompt(self, actor: User, request: ResetSystemPromptRequest) -> SystemPromptItem:
        definition = SYSTEM_PROMPT_BY_KEY.get(request.key)
        if definition is None:
            raise NotFoundError("系统提示词配置不存在", code="SYSTEM_PROMPT_NOT_FOUND")

        record = await get_system_setting(self.repo.session, SYSTEM_PROMPTS_KEY)
        overrides = _extract_overrides(record.value if record is not None else None)
        overrides.pop(definition.key, None)

        saved = await upsert_system_setting(
            self.repo.session,
            SYSTEM_PROMPTS_KEY,
            overrides,
            updated_by=actor.id,
        )
        logger.info("管理员重置系统提示词为默认", actor_id=actor.id, prompt_key=definition.key)
        return _to_item(definition, overrides, saved.updated_at)
