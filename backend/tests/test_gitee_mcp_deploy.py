"""Unit tests for Deploy Protocol v1 directive handling in scripts/gitee_mcp.py."""

from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest


def _load_gitee_mcp_module():
    script_path = Path(__file__).resolve().parents[2] / "scripts" / "gitee_mcp.py"
    spec = importlib.util.spec_from_file_location("gitee_mcp", script_path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules["gitee_mcp"] = module
    spec.loader.exec_module(module)
    return module


gitee_mcp = _load_gitee_mcp_module()


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("auto", "auto"),
        ("SKIP", "skip"),
        ("pip", "pip"),
        ("migrate", "migrate"),
        ("seed", "seed"),
        ("frontend", "frontend"),
        ("backend", "backend"),
        ("all", "all"),
        ("pip, migrate, backend", "pip, migrate, backend"),
        (" Frontend , BACKEND , frontend ", "frontend, backend"),
        ("all, seed", "all, seed"),
    ],
)
def test_parse_deploy_directive_valid(raw: str, expected: str) -> None:
    assert gitee_mcp.parse_deploy_directive(raw) == expected


@pytest.mark.parametrize(
    "raw",
    [
        "",
        "   ",
        "pip,",
        ",backend",
        "pip,,backend",
        "docker",
        "nginx",
        "pip, unknown",
        "auto, backend",
        "backend, auto",
        "skip, frontend",
        "skip, auto",
    ],
)
def test_parse_deploy_directive_invalid(raw: str) -> None:
    with pytest.raises(gitee_mcp.McpError):
        gitee_mcp.parse_deploy_directive(raw)


def test_format_release_title_appends_normalized_tag() -> None:
    assert (
        gitee_mcp.format_release_title("  release: 同步后端与迁移  ", "MIGRATE, backend")
        == "release: 同步后端与迁移 [deploy: migrate, backend]"
    )
    assert (
        gitee_mcp.format_release_title("release: 默认发布")
        == "release: 默认发布 [deploy: auto]"
    )


def test_format_release_title_rejects_empty_or_duplicate_tag() -> None:
    with pytest.raises(gitee_mcp.McpError):
        gitee_mcp.format_release_title("   ", "auto")

    with pytest.raises(gitee_mcp.McpError):
        gitee_mcp.format_release_title("release: 测试 [deploy: skip]", "skip")

    with pytest.raises(gitee_mcp.McpError):
        gitee_mcp.format_release_title("release: 测试 [DEPLOY : auto]", "auto")


def test_pr_ship_defaults_to_main_with_deploy_tag(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
) -> None:
    spec_file = tmp_path / "ship.json"
    spec_file.write_text(
        json.dumps(
            {
                "branch": "fix/ui",
                "title": "fix(frontend): 调整移动端宽度",
                "deploy": "frontend",
                "dry_run": True,
            },
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    parser = gitee_mcp.build_parser()
    args = parser.parse_args(
        ["--owner", "WDG411", "--repo", "agent-react", "pr-ship", "--spec-file", str(spec_file)]
    )
    assert gitee_mcp.cmd_pr_ship(args) == 0
    out = capsys.readouterr().out
    assert "(fix/ui -> main)" in out
    assert "fix(frontend): 调整移动端宽度 [deploy: frontend]" in out
    assert '"merge_method": "merge"' in out


def test_pr_ship_main_defaults_to_auto_and_rejects_non_merge(
    capsys: pytest.CaptureFixture[str],
) -> None:
    parser = gitee_mcp.build_parser()
    args_ok = parser.parse_args(
        [
            "--owner",
            "WDG411",
            "--repo",
            "agent-react",
            "pr-ship",
            "--head",
            "feat/test",
            "--title",
            "feat: 默认部署标签",
            "--dry-run",
        ]
    )
    assert gitee_mcp.cmd_pr_ship(args_ok) == 0
    assert "feat: 默认部署标签 [deploy: auto]" in capsys.readouterr().out

    args_bad = parser.parse_args(
        [
            "--owner",
            "WDG411",
            "--repo",
            "agent-react",
            "pr-ship",
            "--head",
            "feat/test",
            "--title",
            "feat: 非法合并方式",
            "--merge-method",
            "squash",
            "--dry-run",
        ]
    )
    with pytest.raises(gitee_mcp.McpError, match="merge"):
        gitee_mcp.cmd_pr_ship(args_bad)


def test_release_main_dry_run_default_and_skip(capsys: pytest.CaptureFixture[str]) -> None:
    parser = gitee_mcp.build_parser()

    args_default = parser.parse_args(
        ["--owner", "WDG411", "--repo", "agent-react", "release-main", "--title", "release: 常规上线", "--dry-run"]
    )
    assert gitee_mcp.cmd_release_main(args_default) == 0
    out_default = capsys.readouterr().out
    assert "release: 常规上线 [deploy: auto]" in out_default
    assert '"merge_method": "merge"' in out_default

    args_skip = parser.parse_args(
        [
            "--owner",
            "WDG411",
            "--repo",
            "agent-react",
            "release-main",
            "--title",
            "release: Webhook 首次联调",
            "--deploy",
            "skip",
            "--dry-run",
        ]
    )
    assert gitee_mcp.cmd_release_main(args_skip) == 0
    out_skip = capsys.readouterr().out
    assert "release: Webhook 首次联调 [deploy: skip]" in out_skip


@pytest.mark.parametrize("method", ["squash", "rebase"])
def test_release_main_rejects_non_merge_method_in_v1(method: str) -> None:
    parser = gitee_mcp.build_parser()
    args = parser.parse_args(
        [
            "--owner",
            "WDG411",
            "--repo",
            "agent-react",
            "release-main",
            "--title",
            "release: 测试",
            "--merge-method",
            method,
            "--dry-run",
        ]
    )
    with pytest.raises(gitee_mcp.McpError, match="merge"):
        gitee_mcp.cmd_release_main(args)
