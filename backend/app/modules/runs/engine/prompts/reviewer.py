# 面向合规审核模型的系统提示词与外部规则加载器，用于检查候选回复是否违反规则说明或使用条款。

from __future__ import annotations

import os
from pathlib import Path

from app.common.prompts import DEFAULT_REVIEWER_INLINE_RULES, DEFAULT_REVIEWER_SYSTEM_PROMPT

DEFAULT_POLICY_DIR = Path(__file__).resolve().parent / "policies"
_SUPPORTED_EXTENSIONS = {".md", ".txt"}

# 如希望直接把规则写进审核系统提示词，可在控制台「提示词管理」维护，或直接维护外部 policies/ 目录。
REVIEWER_INLINE_RULES = DEFAULT_REVIEWER_INLINE_RULES
REVIEWER_SYSTEM_PROMPT = DEFAULT_REVIEWER_SYSTEM_PROMPT  # 保存 REVIEWER_SYSTEM_PROMPT 使用的原始文本模板。

_policy_cache: dict[Path, tuple[tuple[tuple[str, int, int], ...], list[tuple[str, str]]]] = {}


def _resolve_policy_dir(policy_dir: Path | None = None) -> Path:
    """解析合规规则目录：显式入参 > 环境变量 REVIEW_POLICY_DIR > 默认 policies/ 目录。"""
    if policy_dir is not None:
        return policy_dir
    env_dir = os.getenv("REVIEW_POLICY_DIR", "").strip()
    if env_dir:
        return Path(env_dir)
    return DEFAULT_POLICY_DIR


def load_review_policies(policy_dir: Path | None = None) -> list[tuple[str, str]]:
    """从规则目录加载全部启用的 .md/.txt 规则文件，基于文件 mtime/size 自动热更新缓存。"""
    target_dir = _resolve_policy_dir(policy_dir)
    if not target_dir.is_dir():
        return []

    candidates = sorted(
        path
        for path in target_dir.iterdir()
        if path.is_file()
        and path.suffix.lower() in _SUPPORTED_EXTENSIONS
        and path.name.lower() != "readme.md"
        and not path.name.startswith("_")
    )
    signature = tuple(
        (path.name, stat.st_mtime_ns, stat.st_size)
        for path in candidates
        for stat in (path.stat(),)
    )
    cached = _policy_cache.get(target_dir)
    if cached is not None and cached[0] == signature:
        return cached[1]

    loaded: list[tuple[str, str]] = []
    for path in candidates:
        content = path.read_text(encoding="utf-8").strip()
        if content:
            loaded.append((path.name, content))
    _policy_cache[target_dir] = (signature, loaded)
    return loaded


def has_active_review_rules(
    policy_dir: Path | None = None,
    *,
    base_prompt: str | None = None,
    inline_rules: str | None = None,
) -> bool:
    """判断当前是否配置了任何有效规则条款或自定义审核提示词；全未配置时跳过无效审核调用。"""
    resolved_inline = (REVIEWER_INLINE_RULES if inline_rules is None else inline_rules).strip()
    if resolved_inline:
        return True
    if load_review_policies(policy_dir):
        return True
    resolved_base = (base_prompt or "").strip()
    return bool(resolved_base and resolved_base != REVIEWER_SYSTEM_PROMPT.strip())


def build_reviewer_system_prompt(
    policy_dir: Path | None = None,
    *,
    base_prompt: str | None = None,
    inline_rules: str | None = None,
) -> str:
    """组合基础审核提示词、控制台/内联规则与外部规则文件，生成最终审核系统提示词。"""
    resolved_base = (base_prompt or "").strip() or REVIEWER_SYSTEM_PROMPT
    sections = [resolved_base]

    resolved_inline = (REVIEWER_INLINE_RULES if inline_rules is None else inline_rules).strip()
    if resolved_inline:
        sections.append(f"## 规则说明与使用条款\n\n{resolved_inline}")

    policies = load_review_policies(policy_dir)
    if policies:
        policy_blocks = [f"### 规则文件：{name}\n{content}" for name, content in policies]
        sections.append("## 外部规则说明与使用条款\n\n" + "\n\n".join(policy_blocks))

    if not resolved_inline and not policies:
        sections.append(
            "## 当前规则状态\n\n"
            "当前尚未加载自定义规则说明或使用条款文件。仅拦截明显违法违规或高危有害输出，其余正常回复一律放行（`passed=True`）。"
        )

    return "\n\n".join(sections)
