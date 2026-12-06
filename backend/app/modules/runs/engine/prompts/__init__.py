# 集中导出意图、回复分支和审核的提示词。

from .reviewer import (  # 引入审核提示词与外部规则构建器，供下文使用。
    REVIEWER_INLINE_RULES,
    REVIEWER_SYSTEM_PROMPT,
    build_reviewer_system_prompt,
    has_active_review_rules,
    load_review_policies,
)
from .router import ROUTER_SYSTEM_PROMPT  # 引入 ROUTER_SYSTEM_PROMPT，供下文使用。
from .system import CHITCHAT_PROMPT, NORMAL_PROMPT  # 引入供本文件共用的 CHITCHAT_PROMPT、NORMAL_PROMPT。

__all__ = [  # 列出此模块明确对外提供的符号。
    "CHITCHAT_PROMPT",  # 附加这行文字到当前模板或固定值。
    "NORMAL_PROMPT",  # 附加这行文字到当前模板或固定值。
    "REVIEWER_INLINE_RULES",  # 附加这行文字到当前模板或固定值。
    "REVIEWER_SYSTEM_PROMPT",  # 附加这行文字到当前模板或固定值。
    "ROUTER_SYSTEM_PROMPT",  # 附加这行文字到当前模板或固定值。
    "build_reviewer_system_prompt",  # 附加这行文字到当前模板或固定值。
    "has_active_review_rules",  # 附加这行文字到当前模板或固定值。
    "load_review_policies",  # 附加这行文字到当前模板或固定值。
]  # 结束当前集合。
