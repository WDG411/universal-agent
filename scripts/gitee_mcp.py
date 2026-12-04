#!/usr/bin/env python3
"""Parameterized Gitee remote MCP CLI helper (stdlib-only).

Supports:
  - list-pulls / list-issues
  - issue-create
  - pr-ship (optional push via transient HTTP Basic header -> idempotent create/reuse PR -> verify base -> merge -> auto-prune remote source branch -> optional safe local base sync)
  - release-main (dev -> main release without pruning dev)
"""

from __future__ import annotations

import argparse
import base64
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.error
import urllib.request
from typing import Any

DEFAULT_MCP_URL = "https://api.gitee.com/mcp"
DEFAULT_TOKEN_FILE = Path.home() / ".config" / "gitee-mcp" / "token"
USER_AGENT = "Mozilla/5.0 (compatible; Google-Agent; +https://developers.google.com/crawling/docs/crawlers-fetchers/google-agent)"


class McpError(RuntimeError):
    """Raised when Gitee MCP returns an HTTP, JSON-RPC, or tool error."""


def resolve_token() -> str:
    env_token = os.environ.get("GITEE_ACCESS_TOKEN", "").strip()
    if env_token:
        return env_token
    if DEFAULT_TOKEN_FILE.is_file():
        file_token = DEFAULT_TOKEN_FILE.read_text(encoding="utf-8").strip()
        if file_token:
            return file_token
    raise McpError(
        f"未找到 Gitee 访问令牌：请设置环境变量 GITEE_ACCESS_TOKEN 或写入私有文件 {DEFAULT_TOKEN_FILE}"
    )


def git_output(*args: str, env: dict[str, str] | None = None) -> str:
    proc = subprocess.run(["git", *args], capture_output=True, text=True, check=False, env=env)
    if proc.returncode != 0:
        raise McpError(f"git {' '.join(args)} 执行失败: {proc.stderr.strip()}")
    return proc.stdout.strip()


def git_push_with_token(owner: str, repo: str, branch: str) -> None:
    """Push branch to Gitee using transient HTTP Basic header without temp exec files or .git/config tokens."""
    token = resolve_token()
    basic = base64.b64encode(f"{owner}:{token}".encode("utf-8")).decode("ascii")
    env = os.environ.copy()
    env["GIT_TERMINAL_PROMPT"] = "0"
    remote_url = f"https://gitee.com/{owner}/{repo}.git"
    proc = subprocess.run(
        [
            "git",
            "-c",
            f"http.extraheader=Authorization: Basic {basic}",
            "push",
            remote_url,
            f"HEAD:refs/heads/{branch}",
        ],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )
    if proc.returncode != 0:
        raise McpError(f"git push 失败: {proc.stderr.strip()}")
    print(f"PUSHED: {branch} -> origin/{branch}")


def safe_sync_base(base: str, merged_head: str) -> None:
    """Safely fast-forward local base branch and delete merged local feature branch without --hard or -D."""
    git_output("fetch", "origin", base)
    git_output("checkout", base)
    git_output("merge", "--ff-only", f"origin/{base}")
    if merged_head != base:
        proc = subprocess.run(
            ["git", "branch", "-d", merged_head],
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode == 0:
            print(f"LOCAL_BRANCH_DELETED: {merged_head}")
    print(f"BASE_SYNCED: {base}")


def detect_owner_repo() -> tuple[str, str]:
    remote = git_output("remote", "get-url", "origin")
    match = re.search(r"gitee\.com[:/]([^/]+)/([^/]+?)(?:\.git)?$", remote)
    if not match:
        raise McpError(f"无法从 origin 地址解析 Gitee owner/repo: {remote}，请显式传入 --owner 和 --repo")
    return match.group(1), match.group(2)


def resolve_repo(args: argparse.Namespace) -> tuple[str, str]:
    if args.owner and args.repo:
        return args.owner, args.repo
    owner, repo = detect_owner_repo()
    return args.owner or owner, args.repo or repo


def read_body(args: argparse.Namespace) -> str:
    if getattr(args, "body_file", None):
        return Path(args.body_file).read_text(encoding="utf-8")
    return getattr(args, "body", "") or ""


def mcp_call(tool_name: str, arguments: dict[str, Any], *, req_id: int = 1) -> Any:
    token = resolve_token()
    mcp_url = os.environ.get("GITEE_MCP_URL", DEFAULT_MCP_URL).strip() or DEFAULT_MCP_URL
    payload = json.dumps(
        {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "tools/call",
            "params": {"name": tool_name, "arguments": arguments},
        },
        ensure_ascii=False,
    ).encode("utf-8")

    req = urllib.request.Request(
        mcp_url,
        data=payload,
        method="POST",
        headers={
            "User-Agent": USER_AGENT,
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            raw = resp.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as exc:
        err_body = exc.read().decode("utf-8", "replace")[:300]
        raise McpError(f"MCP HTTP {exc.code}: {err_body}") from exc
    except urllib.error.URLError as exc:
        raise McpError(f"无法连接 Gitee MCP ({mcp_url}): {exc}") from exc

    data = json.loads(raw)
    if "error" in data and data["error"]:
        raise McpError(f"MCP RPC 错误 ({tool_name}): {json.dumps(data['error'], ensure_ascii=False)}")

    result = data.get("result") or {}
    if result.get("isError"):
        raise McpError(f"MCP 工具执行失败 ({tool_name}): {json.dumps(result, ensure_ascii=False)}")

    content = result.get("content") or []
    text = content[0].get("text", "") if content and isinstance(content[0], dict) else ""
    stripped = text.strip()
    if stripped.startswith("{") or stripped.startswith("["):
        try:
            return json.loads(stripped)
        except json.JSONDecodeError:
            return text
    return text


def cmd_list_pulls(args: argparse.Namespace) -> int:
    owner, repo = resolve_repo(args)
    pulls = mcp_call("list_repo_pulls", {"owner": owner, "repo": repo, "state": args.state})
    if not isinstance(pulls, list):
        print(pulls)
        return 0
    if not pulls:
        print(f"({owner}/{repo}) 当前无 {args.state} PR")
        return 0
    for pr in pulls:
        num = pr.get("number")
        title = pr.get("title", "")
        head = (pr.get("head") or {}).get("ref", "?")
        base = (pr.get("base") or {}).get("ref", "?")
        url = pr.get("html_url", "")
        print(f"!{num} [{head} -> {base}] {title} | {url}")
    return 0


def cmd_list_issues(args: argparse.Namespace) -> int:
    owner, repo = resolve_repo(args)
    issues = mcp_call("list_repo_issues", {"owner": owner, "repo": repo, "state": args.state})
    if not isinstance(issues, list):
        print(issues)
        return 0
    if not issues:
        print(f"({owner}/{repo}) 当前无 {args.state} Issue")
        return 0
    for item in issues:
        print(f"{item.get('number')} [{item.get('state')}] {item.get('title')} | {item.get('html_url', '')}")
    return 0


def cmd_issue_create(args: argparse.Namespace) -> int:
    owner, repo = resolve_repo(args)
    title = args.title.strip()
    if not title:
        raise McpError("--title 不能为空")
    params: dict[str, Any] = {"owner": owner, "repo": repo, "title": title}
    body = read_body(args)
    if body:
        params["body"] = body
    if args.labels:
        params["labels"] = args.labels
    if args.dry_run:
        print("[DRY-RUN] create_issue:", json.dumps(params, ensure_ascii=False, indent=2))
        return 0
    created = mcp_call("create_issue", params)
    if isinstance(created, dict):
        print(f"ISSUE_CREATED: {created.get('number')} | {created.get('html_url')}")
    else:
        print(created)
    return 0


def _ship_pr(
    *,
    owner: str,
    repo: str,
    head: str,
    base: str,
    title: str,
    body: str,
    issue: str | None,
    merge_method: str,
    no_merge: bool,
    prune_source_branch: bool,
    allow_main: bool,
    skip_dirty_check: bool,
    push: bool,
    sync_base: bool,
    dry_run: bool,
) -> int:
    if not title.strip():
        raise McpError("--title 不能为空")
    if head == base:
        raise McpError(f"源分支与目标分支相同 ({head})，拒绝操作")
    if base == "main" and not allow_main:
        raise McpError("安全护栏：禁止默认合并到 main 分支，如确认发布上线请显式使用 release-main 或 --allow-main")
    if not skip_dirty_check:
        dirty = git_output("status", "--porcelain")
        if dirty:
            raise McpError("工作区存在未提交改动，请先提交后再提 PR：\n" + dirty)

    create_params: dict[str, Any] = {
        "owner": owner,
        "repo": repo,
        "title": title.strip(),
        "head": head,
        "base": base,
    }
    if body:
        create_params["body"] = body
    if issue:
        create_params["issue"] = issue.lstrip("#")

    if dry_run:
        print("[DRY-RUN] target:", f"{owner}/{repo} ({head} -> {base}) push={push} sync_base={sync_base}")
        print("[DRY-RUN] create_pull:", json.dumps(create_params, ensure_ascii=False, indent=2))
        if not no_merge:
            print(
                "[DRY-RUN] merge_pull:",
                json.dumps(
                    {
                        "merge_method": merge_method,
                        "prune_source_branch": prune_source_branch,
                        "close_related_issue": bool(issue),
                    },
                    ensure_ascii=False,
                ),
            )
        return 0

    if push:
        git_push_with_token(owner, repo, head)

    open_pulls = mcp_call("list_repo_pulls", {"owner": owner, "repo": repo, "state": "open"}, req_id=1)
    existing = None
    if isinstance(open_pulls, list):
        for pr in open_pulls:
            pr_head = (pr.get("head") or {}).get("ref")
            pr_base = (pr.get("base") or {}).get("ref")
            if pr_head == head and pr_base == base:
                existing = pr
                break

    if existing:
        pr_number = int(existing["number"])
        pr_url = existing.get("html_url", "")
        print(f"PR_REUSED: !{pr_number} | {pr_url}")
    else:
        created = mcp_call("create_pull", create_params, req_id=2)
        if not isinstance(created, dict) or "number" not in created:
            raise McpError(f"create_pull 返回异常: {created}")
        pr_number = int(created["number"])
        pr_url = created.get("html_url", "")
        print(f"PR_CREATED: !{pr_number} | {pr_url}")

    detail = mcp_call("get_pull_detail", {"owner": owner, "repo": repo, "number": pr_number}, req_id=3)
    actual_base = (detail.get("base") or {}).get("ref") if isinstance(detail, dict) else None
    if actual_base != base:
        raise McpError(f"安全护栏：PR !{pr_number} 实际目标分支为 {actual_base!r}，与预期 {base!r} 不符，已中止合并")

    if no_merge:
        return 0

    merge_params: dict[str, Any] = {
        "owner": owner,
        "repo": repo,
        "number": pr_number,
        "merge_method": merge_method,
        "prune_source_branch": prune_source_branch,
        "title": f"!{pr_number} {title.strip()}",
    }
    if issue:
        merge_params["close_related_issue"] = True
    merged = mcp_call("merge_pull", merge_params, req_id=4)
    print(f"PR_MERGED: !{pr_number} ({head} -> {base}, prune={prune_source_branch}) | {merged}")

    if sync_base:
        safe_sync_base(base, head)
    return 0


def cmd_pr_ship(args: argparse.Namespace) -> int:
    owner, repo = resolve_repo(args)
    head = args.head or git_output("rev-parse", "--abbrev-ref", "HEAD")
    return _ship_pr(
        owner=owner,
        repo=repo,
        head=head,
        base=args.base,
        title=args.title,
        body=read_body(args),
        issue=args.issue,
        merge_method=args.merge_method,
        no_merge=args.no_merge,
        prune_source_branch=not args.keep_branch,
        allow_main=args.allow_main,
        skip_dirty_check=args.skip_dirty_check,
        push=args.push,
        sync_base=args.sync_base,
        dry_run=args.dry_run,
    )


def cmd_release_main(args: argparse.Namespace) -> int:
    owner, repo = resolve_repo(args)
    return _ship_pr(
        owner=owner,
        repo=repo,
        head="dev",
        base="main",
        title=args.title,
        body=read_body(args),
        issue=None,
        merge_method=args.merge_method,
        no_merge=args.no_merge,
        prune_source_branch=False,
        allow_main=True,
        skip_dirty_check=True,
        push=False,
        sync_base=False,
        dry_run=args.dry_run,
    )


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Gitee 远程 MCP 自动化协作脚本")
    parser.add_argument("--owner", help="仓库所有者（默认从 git origin 自动解析）")
    parser.add_argument("--repo", help="仓库名称（默认从 git origin 自动解析）")
    sub = parser.add_subparsers(dest="command", required=True)

    p_lp = sub.add_parser("list-pulls", help="列出 PR")
    p_lp.add_argument("--state", default="open", choices=["open", "closed", "merged", "all"])
    p_lp.set_defaults(func=cmd_list_pulls)

    p_li = sub.add_parser("list-issues", help="列出 Issue")
    p_li.add_argument("--state", default="open", choices=["open", "progressing", "closed", "rejected", "all"])
    p_li.set_defaults(func=cmd_list_issues)

    p_ic = sub.add_parser("issue-create", help="创建 Issue")
    p_ic.add_argument("--title", required=True)
    p_ic.add_argument("--body", default="")
    p_ic.add_argument("--body-file")
    p_ic.add_argument("--labels", default="")
    p_ic.add_argument("--dry-run", action="store_true")
    p_ic.set_defaults(func=cmd_issue_create)

    p_ps = sub.add_parser("pr-ship", help="推送（可选）、幂等创建 PR、复核并合并（默认自动删除远端源分支）")
    p_ps.add_argument("--title", required=True)
    p_ps.add_argument("--body", default="")
    p_ps.add_argument("--body-file")
    p_ps.add_argument("--head", help="源分支（默认当前 git 分支）")
    p_ps.add_argument("--base", default="dev", help="目标分支（默认 dev）")
    p_ps.add_argument("--issue", help="关联 Gitee Issue 编号")
    p_ps.add_argument("--merge-method", default="merge", choices=["merge", "squash", "rebase"])
    p_ps.add_argument("--no-merge", action="store_true", help="仅创建 PR 不合并")
    p_ps.add_argument("--keep-branch", action="store_true", help="合并后保留远端源分支")
    p_ps.add_argument("--push", action="store_true", help="提交 PR 前通过瞬时 HTTP 认证头自动推送源分支")
    p_ps.add_argument("--sync-base", action="store_true", help="合并后安全快进同步本地目标分支并清理已合入的本地特性分支")
    p_ps.add_argument("--allow-main", action="store_true", help="显式允许目标分支为 main")
    p_ps.add_argument("--skip-dirty-check", action="store_true")
    p_ps.add_argument("--dry-run", action="store_true")
    p_ps.set_defaults(func=cmd_pr_ship)

    p_rm = sub.add_parser("release-main", help="将 dev 发布合并到 main（保留 dev 分支）")
    p_rm.add_argument("--title", required=True)
    p_rm.add_argument("--body", default="")
    p_rm.add_argument("--body-file")
    p_rm.add_argument("--merge-method", default="merge", choices=["merge", "squash", "rebase"])
    p_rm.add_argument("--no-merge", action="store_true")
    p_rm.add_argument("--dry-run", action="store_true")
    p_rm.set_defaults(func=cmd_release_main)

    return parser


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()
    try:
        return args.func(args)
    except McpError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
