"""语音通话两层语义打断判定（Semantic Barge-in）：

第一层由前端声学 VAD + AEC 过滤短促杂音；
第二层在后端完成快速 ASR 后，先经零延迟规则门控筛掉常见附和词/语气词与明确停播指令，
再对实质性插话调用轻量语义模型结合当前 AI 播报上下文判断是否属于有效打断。
"""

from __future__ import annotations

import asyncio
from collections.abc import Mapping
import re
from typing import Literal

from langchain_core.messages import HumanMessage, SystemMessage
from pydantic import BaseModel

from app.core.logging import get_logger
from app.modules.models.service import get_user_catalog

from .schemas import BargeInAction, BargeInResponse

logger = get_logger(__name__)

_SEMANTIC_TIMEOUT_SECONDS = 2.5
_MAX_SPEAKING_CONTEXT_CHARS = 400
_STRIP_RE = re.compile(r"[\s，。！？、,.!?;；：:\"'“”‘’（）()~～…·\-—_]+")

_BACKCHANNEL_EXACT: frozenset[str] = frozenset({
    "嗯", "嗯嗯", "嗯哼", "嗯呐", "哦", "哦哦", "噢", "噢噢", "啊", "啊啊", "哎", "唉", "诶", "喂",
    "好", "好的", "好吧", "好嘞", "好呀", "好啊", "好滴", "行", "行吧", "行啊", "中",
    "对", "对对", "对的", "对呀", "对啊", "是的", "是", "是啊", "没错", "确实", "就是",
    "明白", "明白了", "知道", "知道了", "了解", "了解了", "懂了", "收到", "清楚了",
    "继续", "接着说", "你说", "你继续", "然后呢", "后来呢",
    "哈哈", "哈哈哈", "哈哈哈哈", "呵呵", "嘿嘿", "嘻嘻", "哇", "哇塞", "厉害", "牛", "可以", "没问题", "不错",
    "ok", "okay", "yes", "yeah", "yep", "uh", "uhhuh", "hmm", "mm", "mhm", "right", "sure", "gotit",
})

_EXPLICIT_STOP_PREFIXES: tuple[str, ...] = (
    "停", "停下", "停一下", "暂停", "别说了", "不要说了", "先别说", "打断", "打断一下",
    "等一下", "等会", "等会儿", "等等", "先等等", "稍等", "闭嘴", "安静",
    "换个话题", "换一个", "不对", "错了", "说错了", "不是这个", "算了", "不用了", "重新说",
    "stop", "wait", "holdon", "shutup",
)

_QUESTION_OR_INTENT_HINTS: tuple[str, ...] = (
    "什么", "怎么", "为什么", "为啥", "哪个", "哪些", "多少", "几个", "几点", "哪里", "在哪", "谁",
    "能不能", "可以吗", "帮我", "给我", "查一下", "告诉我", "解释", "换成", "改成", "其实", "但是", "不过", "我想", "我要",
)

_BARGE_IN_SYSTEM_PROMPT = (
    "你是实时语音通话的语义打断判定器。AI 正在语音播报回答，用户在此期间插了一句话。\n"
    "请结合 AI 正在说的内容，判断用户的插话是否需要立刻打断 AI 并转为响应用户的新诉求：\n"
    "- 返回 ignore：用户只是随口附和、赞同、感叹、复述、自言自语或碎碎念（例如“原来如此”“有道理”“我想想”“真不错”“接着讲”），没有要求 AI 停下或转向新问题。\n"
    "- 返回 interrupt：用户提出了新问题、追问、纠正错误、补充关键条件、切换话题，或明确要求 AI 停下/重说。\n"
    "只输出结构化判定结果。"
)


class _BargeInVerdict(BaseModel):
    action: Literal["interrupt", "ignore"]


def _normalize(text: str) -> str:
    return _STRIP_RE.sub("", text).lower()


def classify_barge_in_fast(text: str) -> tuple[BargeInAction, str] | None:
    """零延迟规则门控：命中明确附和词或强停指令时直接返回判定，否则交由语义模型。"""
    raw = text.strip()
    normalized = _normalize(raw)
    if not normalized:
        return "ignore", "empty"
    if normalized in _BACKCHANNEL_EXACT:
        return "ignore", "backchannel"
    segments = [seg for seg in _STRIP_RE.split(raw.lower()) if seg]
    if segments and all(seg in _BACKCHANNEL_EXACT for seg in segments):
        return "ignore", "backchannel"
    if any(normalized == prefix or normalized.startswith(prefix) for prefix in _EXPLICIT_STOP_PREFIXES):
        return "interrupt", "explicit_stop"
    if len(normalized) <= 2 and "?" not in raw and "？" not in raw:
        return "ignore", "short_noise"
    return None


def _fallback_heuristic(text: str) -> tuple[BargeInAction, str]:
    raw = text.strip()
    normalized = _normalize(raw)
    if "?" in raw or "？" in raw:
        return "interrupt", "fallback_question"
    if any(hint in normalized for hint in _QUESTION_OR_INTENT_HINTS):
        return "interrupt", "fallback_intent"
    if len(normalized) >= 6:
        return "interrupt", "fallback_long_utterance"
    return "ignore", "fallback_backchannel"


async def _resolve_classifier_model(user_id: int, models: Mapping[str, str] | None = None):
    catalog = await get_user_catalog(user_id)
    for role in ("router", "chitchat", "normal"):
        candidate = (models or {}).get(role)
        if candidate:
            try:
                return catalog.get(candidate, disable_streaming=True)
            except Exception:  # noqa: BLE001
                continue
        try:
            resolved = catalog.resolve_role(role)
            return catalog.get(resolved, disable_streaming=True)
        except Exception:  # noqa: BLE001
            continue
    return None


async def evaluate_barge_in(
    *,
    user_id: int,
    text: str,
    speaking_context: str = "",
    models: Mapping[str, str] | None = None,
) -> BargeInResponse:
    """对转写出的用户插话文本进行规则 + 语义两级打断判定。"""
    cleaned = text.strip()
    fast = classify_barge_in_fast(cleaned)
    if fast is not None:
        action, reason = fast
        return BargeInResponse(action=action, text=cleaned, reason=reason)

    try:
        model = await _resolve_classifier_model(user_id, models)
    except Exception as exc:  # noqa: BLE001
        logger.warning("语义打断判定获取模型目录失败，回退规则判定", user_id=user_id, reason=str(exc))
        model = None

    if model is None:
        action, reason = _fallback_heuristic(cleaned)
        return BargeInResponse(action=action, text=cleaned, reason=reason)

    structured = getattr(model, "with_structured_output", None)
    if not callable(structured):
        action, reason = _fallback_heuristic(cleaned)
        return BargeInResponse(action=action, text=cleaned, reason=reason)

    context_tail = speaking_context.strip()[-_MAX_SPEAKING_CONTEXT_CHARS:]
    prompt = (
        f"AI 正在播报的内容：{context_tail or '（刚开始播报）'}\n"
        f"用户插话内容：{cleaned}"
    )
    try:
        verdict = await asyncio.wait_for(
            structured(_BargeInVerdict).ainvoke(
                [SystemMessage(content=_BARGE_IN_SYSTEM_PROMPT), HumanMessage(content=prompt)],
                config={"tags": ["nostream"]},
            ),
            timeout=_SEMANTIC_TIMEOUT_SECONDS,
        )
        if isinstance(verdict, _BargeInVerdict):
            reason = "semantic_interrupt" if verdict.action == "interrupt" else "semantic_backchannel"
            return BargeInResponse(action=verdict.action, text=cleaned, reason=reason)
    except asyncio.TimeoutError:
        logger.warning("语义打断判定超时，回退启发式判定", user_id=user_id, text=cleaned)
    except Exception as exc:  # noqa: BLE001
        logger.warning("语义打断判定异常，回退启发式判定", user_id=user_id, reason=str(exc))

    action, reason = _fallback_heuristic(cleaned)
    return BargeInResponse(action=action, text=cleaned, reason=reason)
