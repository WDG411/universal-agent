# 面向合规审核模型的系统提示词与外部规则加载器，负责将基础裁决原则与动态规则条款解耦拼接。

from __future__ import annotations

from pathlib import Path

from app.common.prompts import DEFAULT_REVIEWER_INLINE_RULES, DEFAULT_REVIEWER_SYSTEM_PROMPT
from app.core.config import settings

DEFAULT_POLICY_DIR = Path(__file__).resolve().parent / "policies"
_SUPPORTED_EXTENSIONS = {".md", ".txt"}

REVIEWER_INLINE_RULES = DEFAULT_REVIEWER_INLINE_RULES
REVIEWER_SYSTEM_PROMPT = DEFAULT_REVIEWER_SYSTEM_PROMPT

_policy_cache: dict[Path, tuple[tuple[tuple[str, int, int], ...], list[tuple[str, str]]]] = {}


def _resolve_policy_dir(policy_dir: Path | None = None) -> Path:
    """解析合规规则目录：显式入参 > settings.review.policy_path > 默认 policies/ 目录。"""
    if policy_dir is not None:
        return policy_dir
    configured = settings.review.policy_path
    if configured is not None:
        return configured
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


def build_reviewer_system_prompt(
    policy_dir: Path | None = None,
    *,
    base_prompt: str | None = None,
    inline_rules: str | None = None,
) -> str:
    """将基础审核提示词与动态规则条款解耦拼接，生成最终审核系统提示词。"""
    resolved_base = (base_prompt or "").strip() or REVIEWER_SYSTEM_PROMPT
    sections = [resolved_base]

    resolved_inline = (REVIEWER_INLINE_RULES if inline_rules is None else inline_rules).strip()
    if resolved_inline:
        sections.append(f"## 规则条款\n\n{resolved_inline}")

    policies = load_review_policies(policy_dir)
    if policies:
        policy_blocks = [f"### 规则文件：{name}\n{content}" for name, content in policies]
        sections.append("## 外部规则文件\n\n" + "\n\n".join(policy_blocks))

    if not resolved_inline and not policies:
        sections.append("## 默认基线\n\n未配置自定义规则，仅拦截明显违法或高危有害内容。")

    return "\n\n".join(sections)
