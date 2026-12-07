# 模型额度消耗记录器与免费额度耗尽（403 AllocationQuota.FreeTierOnly）熔断标记（位于 infra 层，供业务模块单向调用）。

from __future__ import annotations

from sqlalchemy import text

from app.core.logging import get_logger
from app.infra.database import open_session

logger = get_logger(__name__)

_INCREMENT_QUOTA_SQL = text("""
UPDATE model_catalog.models
SET quota_used = quota_used + :delta
WHERE user_id = :user_id
  AND (id = :model_ref OR lower(upstream_name) = lower(:model_ref))
  AND quota_total IS NOT NULL
""")

_MARK_EXHAUSTED_SQL = text("""
UPDATE model_catalog.models
SET quota_exhausted = true,
    quota_used = COALESCE(quota_total, quota_used)
WHERE user_id = :user_id
  AND (id = :model_ref OR lower(upstream_name) = lower(:model_ref))
""")


def estimate_text_tokens(text_content: str) -> int:
    """当上游流式分片未返回 usage_metadata 时，按中英混合文本经验密度估算 Token 消耗。"""
    stripped = text_content.strip()
    if not stripped:
        return 0
    return max(1, (len(stripped) + 1) // 2)


def is_free_tier_exhausted_error(exc: BaseException | str) -> bool:
    """识别阿里云百炼返回的 403 AllocationQuota.FreeTierOnly（免费额度已用尽）错误。"""
    if isinstance(exc, str):
        lower = exc.lower()
        return "allocationquota.freetieronly" in lower or ("403" in lower and "freetieronly" in lower)

    visited: set[int] = set()
    current: BaseException | None = exc
    while current is not None and id(current) not in visited:
        visited.add(id(current))
        candidates = [
            str(current),
            str(getattr(current, "body", "") or ""),
            str(getattr(current, "message", "") or ""),
            str(getattr(current, "code", "") or ""),
        ]
        for raw in candidates:
            lower = raw.lower()
            if "allocationquota.freetieronly" in lower or "freetieronly" in lower:
                return True
        current = current.__cause__ or current.__context__
    return False


async def record_model_quota_usage(
    *,
    user_id: int,
    model_ref: str | None,
    amount: int,
) -> None:
    """按用户与模型 ID/上游名原子累加已用额度；未配置总额度或数据库短暂异常时静默跳过。"""
    if not model_ref or amount <= 0:
        return
    try:
        async with open_session() as session:
            await session.execute(
                _INCREMENT_QUOTA_SQL,
                {"delta": int(amount), "user_id": int(user_id), "model_ref": model_ref},
            )
            await session.commit()
    except Exception:
        logger.warning(
            "记录模型额度消耗失败，已跳过",
            user_id=user_id,
            model_ref=model_ref,
            amount=amount,
            exc_info=True,
        )


async def mark_model_quota_exhausted(
    *,
    user_id: int,
    model_ref: str | None,
) -> None:
    """收到百炼 403 AllocationQuota.FreeTierOnly 时，立即标记该模型免费额度已用尽。"""
    if not model_ref:
        return
    try:
        async with open_session() as session:
            await session.execute(
                _MARK_EXHAUSTED_SQL,
                {"user_id": int(user_id), "model_ref": model_ref},
            )
            await session.commit()
        logger.warning("检测到百炼免费额度已用尽，已更新模型状态", user_id=user_id, model_ref=model_ref)
    except Exception:
        logger.warning(
            "标记模型免费额度耗尽失败，已跳过",
            user_id=user_id,
            model_ref=model_ref,
            exc_info=True,
        )
