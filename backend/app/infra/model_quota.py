# 模型额度消耗记录器（位于 infra 层供各业务模块单向调用，异常静默降级不阻断主链路）。

from __future__ import annotations

from sqlalchemy import text

from app.core.logging import get_logger
from app.infra.database import open_session

logger = get_logger(__name__)

_INCREMENT_QUOTA_SQL = text("""
UPDATE model_catalog.models
SET quota_used = quota_used + :delta
WHERE user_id = :user_id
  AND (id = :model_ref OR upstream_name = :model_ref)
  AND quota_total IS NOT NULL
""")


def estimate_text_tokens(text_content: str) -> int:
    """当上游流式分片未返回 usage_metadata 时，按中英混合文本经验密度估算 Token 消耗。"""
    stripped = text_content.strip()
    if not stripped:
        return 0
    return max(1, (len(stripped) + 1) // 2)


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
