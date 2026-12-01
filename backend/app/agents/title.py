import asyncio

from langchain_core.messages import HumanMessage, SystemMessage

from app.agents.prompts import TITLE_SYSTEM_PROMPT
from app.agents.schemas import ThreadTitleResult
from app.core.logging import get_logger
from app.infra.llm import get_chat_model, get_role_model
from app.infra.llm.roles import structured_chat_role

logger = get_logger(__name__)

MAX_TITLE_LENGTH = 20


def _clean_title(raw: str) -> str:
    cleaned = raw.strip().rstrip("。！？!?.，,：:").strip("\"'“”‘’《》【】").rstrip("。！？!?.，,：:")
    return cleaned[:MAX_TITLE_LENGTH].strip()


def _fallback_title(user_message: str) -> str:
    compact = " ".join(user_message.split())
    return _clean_title(compact)[:16] or "新会话"


async def generate_thread_title(user_message: str, *, model_name: str | None = None) -> str:
    """使用 roles.router 模型识别用户意图并生成会话标题，异常时降级截取原消息"""
    try:
        model = (
            get_chat_model(model_name, with_fallback=False)
            if model_name else get_role_model(structured_chat_role("title"), disable_streaming=True)
        )
        structured_model = model.with_structured_output(ThreadTitleResult)

        async with asyncio.timeout(3):
            result = await structured_model.ainvoke(
                [
                    SystemMessage(content=TITLE_SYSTEM_PROMPT),
                    HumanMessage(content=user_message),
                ]
            )
        title = _clean_title(result.title) if isinstance(result, ThreadTitleResult) else ""
        if title:
            logger.info("会话自动起标题完成", intent=result.intent, title=title)
            return title
    except Exception:  # noqa: BLE001
        logger.warning("意图识别起标题失败，使用降级标题", exc_info=True)

    return _fallback_title(user_message)
