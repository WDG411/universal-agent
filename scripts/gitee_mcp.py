#!/usr/bin/env python3
"""Parameterized Gitee remote MCP CLI helper (stdlib-only).

Supports:
  - repo-status: read-only current branch, working tree status, and last 5 commits
  - work-start: create/switch to a working branch from base (default: main) without raw git shell commands
  - list-pulls / pr-detail / list-issues / issue-comments
  - issue-create
  - pr-ship: unified main-first release pipeline (optional branch -> stage -> commit -> push -> create/reuse PR -> verify base -> merge with [deploy: ...] tag -> prune remote branch -> safe local base sync), accepting CLI flags or --spec-file JSON manifest (defaults to .agent-tmp/ship.json when present)
  - release-main: compatibility command for dev -> main release without pruning dev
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
import time
import urllib.error
import urllib.request
from typing import Any

DEFAULT_MCP_URL = "https://api.gitee.com/mcp"
DEFAULT_TOKEN_FILE = Path.home() / ".config" / "gitee-mcp" / "token"
DEFAULT_SHIP_SPEC_FILE = Path(".agent-tmp") / "ship.json"
DEFAULT_GITHUB_TOKEN_FILES: tuple[Path, ...] = (
    Path.home() / ".config" / "github_token",
    Path.home() / ".config" / "github" / "token",
)
DEFAULT_GITHUB_MIRROR_REPO = "WDG411/universal-agent"
USER_AGENT = "Mozilla/5.0 (compatible; Google-Agent; +https://developers.google.com/crawling/docs/crawlers-fetchers/google-agent)"

DEPLOY_ALLOWED_ACTIONS: tuple[str, ...] = (
    "skip",
    "auto",
    "pip",
    "migrate",
    "seed",
    "frontend",
    "backend",
    "all",
)
DEPLOY_ALLOWED_SET: frozenset[str] = frozenset(DEPLOY_ALLOWED_ACTIONS)
DEPLOY_EXCLUSIVE_ACTIONS: frozenset[str] = frozenset({"skip", "auto"})
DEPLOY_TAG_PATTERN = re.compile(r"\[deploy\s*:", re.IGNORECASE)

ALLOWED_SHIP_SPEC_KEYS: frozenset[str] = frozenset({
    "branch",
    "stage",
    "stage_all",
    "message",
    "title",
    "body",
    "body_file",
    "head",
    "base",
    "deploy",
    "issue",
    "merge_method",
    "no_merge",
    "keep_branch",
    "skip_dirty_check",
    "push",
    "sync_base",
    "mirror_github",
    "github_repo",
    "dry_run",
    "allow_main",
})

SHIP_SPEC_BOOL_KEYS: frozenset[str] = frozenset({
    "stage_all",
    "no_merge",
    "keep_branch",
    "skip_dirty_check",
    "push",
    "sync_base",
    "mirror_github",
    "dry_run",
    "allow_main",
})

MISNAMED_SHIP_SPEC_HINTS: dict[str, str] = {
    "commit_message": "message",
    "commit_msg": "message",
    "commit": "message",
    "pr_title": "title",
    "pr_body": "body",
    "description": "body",
    "target_branch": "base",
    "source_branch": "head",
    "files": "stage",
    "paths": "stage",
    "deploy_action": "deploy",
    "deploy_mode": "deploy",
    "issue_id": "issue",
    "issue_number": "issue",
}


class McpError(RuntimeError):
    """Raised when Gitee MCP returns an HTTP, JSON-RPC, or tool error."""


def parse_deploy_directive(raw: str) -> str:
    """Validate and normalize a --deploy directive string according to Deploy Protocol v1."""
    if raw is None or not str(raw).strip():
        raise McpError(
            f"--deploy 不能为空；允许值: {', '.join(DEPLOY_ALLOWED_ACTIONS)}"
        )

    parts = [part.strip().lower() for part in str(raw).split(",")]
    if any(not part for part in parts):
        raise McpError(
            f"--deploy 包含空动作 ({raw!r})；请使用逗号分隔合法动作，如: pip, backend"
        )

    normalized: list[str] = []
    seen: set[str] = set()
    for action in parts:
        if action not in DEPLOY_ALLOWED_SET:
            raise McpError(
                f"未知部署动作 {action!r}；仅允许: {', '.join(DEPLOY_ALLOWED_ACTIONS)}"
            )
        if action not in seen:
            seen.add(action)
            normalized.append(action)

    if len(normalized) > 1 and any(action in DEPLOY_EXCLUSIVE_ACTIONS for action in normalized):
        raise McpError(
            f"--deploy 中的 auto 和 skip 只能单独使用，不能与其他动作组合: {raw!r}"
        )

    return ", ".join(normalized)


def format_release_title(title: str, deploy_directive: str = "auto") -> str:
    """Append a validated [deploy: ...] tag to a main-branch merge title."""
    clean_title = title.strip()
    if not clean_title:
        raise McpError("--title 不能为空")
    if DEPLOY_TAG_PATTERN.search(clean_title):
        raise McpError(
            "标题中已包含 [deploy: ...] 标签，请移除手动标签并改用 --deploy 参数指定，避免出现多个标签"
        )
    normalized = parse_deploy_directive(deploy_directive)
    return f"{clean_title} [deploy: {normalized}]"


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


def _git_basic_auth_env(username: str, token: str) -> dict[str, str]:
    """Build git subprocess env injecting HTTP Basic auth via GIT_CONFIG_* (never exposing tokens in argv)."""
    basic = base64.b64encode(f"{username}:{token}".encode("utf-8")).decode("ascii")
    env = os.environ.copy()
    env["GIT_TERMINAL_PROMPT"] = "0"
    env["GIT_CONFIG_COUNT"] = "1"
    env["GIT_CONFIG_KEY_0"] = "http.extraheader"
    env["GIT_CONFIG_VALUE_0"] = f"Authorization: Basic {basic}"
    return env


def _git_fetch_origin_with_token(branch: str) -> None:
    """Fetch origin/<branch> with transient Basic auth when token is available (supports private repos)."""
    env = os.environ.copy()
    env["GIT_TERMINAL_PROMPT"] = "0"
    try:
        owner, _ = detect_owner_repo()
        token = resolve_token()
        env = _git_basic_auth_env(owner, token)
    except McpError:
        pass
    git_output("fetch", "origin", branch, env=env)


def ensure_branch(branch: str, *, base: str = "main") -> str:
    """Create or switch to target feature branch; uses explicit base when worktree is clean."""
    target = branch.strip()
    if not target:
        raise McpError("分支名不能为空")
    current = git_output("rev-parse", "--abbrev-ref", "HEAD")
    if current == target:
        return target
    exists = subprocess.run(
        ["git", "show-ref", "--verify", "--quiet", f"refs/heads/{target}"],
        capture_output=True,
        check=False,
    ).returncode == 0
    if exists:
        git_output("checkout", target)
        print(f"BRANCH_SWITCHED: {target}")
    else:
        clean = not git_output("status", "--porcelain")
        base_exists = subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", base],
            capture_output=True,
            check=False,
        ).returncode == 0
        if clean and base_exists and current != base:
            git_output("checkout", "-b", target, base)
            print(f"BRANCH_CREATED: {target} (from {base})")
        else:
            git_output("checkout", "-b", target)
            print(f"BRANCH_CREATED: {target} (from {current or base})")
    return target


def stage_and_commit(
    *,
    stage_paths: list[str] | None,
    stage_all: bool,
    message: str,
) -> bool:
    """Stage specified paths (or all changes) and commit if worktree has staged diffs."""
    commit_msg = message.strip()
    if not commit_msg:
        raise McpError("提交说明 (--message) 不能为空")

    dirty = git_output("status", "--porcelain")
    if not dirty:
        print("COMMIT_SKIPPED: 工作区已干净")
        return False

    paths = [p.strip() for p in (stage_paths or []) if p and p.strip()]
    use_all = stage_all or not paths or any(p.upper() in {"ALL", "*"} for p in paths)
    if use_all:
        git_output("add", "-A")
        print("STAGED: ALL")
    else:
        git_output("add", "--", *paths)
        print(f"STAGED: {', '.join(paths)}")

    staged_diff = subprocess.run(
        ["git", "diff", "--cached", "--quiet"],
        capture_output=True,
        check=False,
    ).returncode
    if staged_diff == 0:
        print("COMMIT_SKIPPED: 暂存区无变更")
        return False

    git_output("commit", "-m", commit_msg)
    short_sha = git_output("rev-parse", "--short", "HEAD")
    print(f"COMMITTED: {short_sha} | {commit_msg}")
    return True


def git_push_with_token(owner: str, repo: str, branch: str) -> None:
    """Push branch to Gitee using transient GIT_CONFIG_* HTTP Basic header (never exposing tokens in argv)."""
    token = resolve_token()
    env = _git_basic_auth_env(owner, token)
    remote_url = f"https://gitee.com/{owner}/{repo}.git"
    proc = subprocess.run(
        ["git", "push", remote_url, f"HEAD:refs/heads/{branch}"],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )
    if proc.returncode != 0:
        raise McpError(f"git push 失败: {proc.stderr.strip()}")
    print(f"PUSHED: {branch} -> origin/{branch}")


def resolve_github_token() -> str:
    for env_key in ("GITHUB_TOKEN", "GH_TOKEN"):
        val = os.environ.get(env_key, "").strip()
        if val:
            return val
    for path in DEFAULT_GITHUB_TOKEN_FILES:
        if path.is_file():
            val = path.read_text(encoding="utf-8").strip()
            if val:
                return val
    raise McpError("未找到 GitHub 访问令牌：请设置环境变量 GITHUB_TOKEN 或配置本地令牌文件")


def mirror_branch_to_github(
    branch: str,
    *,
    github_repo: str = DEFAULT_GITHUB_MIRROR_REPO,
) -> None:
    """Fetch origin/<branch> and mirror-push to GitHub via transient Basic auth header, then list latest Actions runs."""
    token = resolve_github_token()
    _git_fetch_origin_with_token(branch)
    head_info = git_output("log", "-1", "--format=%h | %s", f"origin/{branch}")
    print(f"ORIGIN_{branch.upper()}: {head_info}")

    env = _git_basic_auth_env("x-access-token", token)
    remote_url = f"https://github.com/{github_repo}.git"
    proc = subprocess.run(
        ["git", "push", remote_url, f"origin/{branch}:refs/heads/{branch}"],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )
    if proc.returncode != 0:
        raise McpError(f"GitHub 镜像推送失败: {proc.stderr.strip()}")
    push_note = (proc.stderr or proc.stdout).strip()
    print(f"GITHUB_MIRROR_PUSHED: {branch} -> {github_repo}:{branch}")
    if push_note:
        for line in push_note.splitlines()[-3:]:
            print(f"  {line}")

    time.sleep(2.5)
    api_url = f"https://api.github.com/repos/{github_repo}/actions/runs?branch={branch}&per_page=3"
    req = urllib.request.Request(
        api_url,
        headers={
            "User-Agent": USER_AGENT,
            "Authorization": f"Bearer {token}",
            "Accept": "application/vnd.github+json",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            data = json.loads(resp.read().decode("utf-8", "replace"))
        for run in (data.get("workflow_runs") or [])[:2]:
            num = run.get("run_number")
            status = run.get("status")
            conclusion = run.get("conclusion")
            sha = str(run.get("head_sha") or "")[:7]
            url = run.get("html_url") or ""
            print(f"ACTIONS_RUN: #{num} status={status} conclusion={conclusion} sha={sha} url={url}")
    except Exception as exc:
        print(f"ACTIONS_QUERY_WARN: 查询 GitHub Actions 状态失败: {exc}")


def safe_sync_base(base: str, merged_head: str) -> None:
    """Safely fast-forward local base branch and delete merged local feature branch without --hard or -D."""
    _git_fetch_origin_with_token(base)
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


def read_body(args: argparse.Namespace, fallback: str = "") -> str:
    if getattr(args, "body_file", None):
        return Path(args.body_file).read_text(encoding="utf-8")
    return getattr(args, "body", "") or fallback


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
            content_type = resp.headers.get("Content-Type", "")
            raw = resp.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as exc:
        err_body = exc.read().decode("utf-8", "replace")[:300]
        raise McpError(f"MCP HTTP {exc.code}: {err_body}") from exc
    except urllib.error.URLError as exc:
        raise McpError(f"无法连接 Gitee MCP ({mcp_url}): {exc}") from exc

    raw_stripped = raw.strip()
    if "text/event-stream" in content_type.lower() or raw_stripped.startswith(("event:", "data:")):
        data_lines = [
            line[5:].strip()
            for line in raw_stripped.splitlines()
            if line.startswith("data:") and line[5:].strip()
        ]
        if not data_lines:
            raise McpError(f"MCP SSE 响应缺少 data 载荷: {raw_stripped[:200]}")
        data = json.loads(data_lines[-1])
    else:
        data = json.loads(raw_stripped)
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


def cmd_repo_status(_args: argparse.Namespace) -> int:
    branch = git_output("rev-parse", "--abbrev-ref", "HEAD")
    status = git_output("status", "--short")
    commits = git_output("log", "-n", "5", "--oneline")
    print(f"BRANCH: {branch}")
    print("STATUS:")
    print(status if status else "  (clean)")
    print("RECENT_COMMITS:")
    for line in commits.splitlines():
        print(f"  {line}")
    return 0


def cmd_work_start(args: argparse.Namespace) -> int:
    if args.sync:
        _git_fetch_origin_with_token(args.from_base)
        git_output("checkout", args.from_base)
        git_output("merge", "--ff-only", f"origin/{args.from_base}")
    ensure_branch(args.branch, base=args.from_base)
    return 0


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


def cmd_pr_detail(args: argparse.Namespace) -> int:
    owner, repo = resolve_repo(args)
    detail = mcp_call("get_pull_detail", {"owner": owner, "repo": repo, "number": args.number})
    if not isinstance(detail, dict):
        print(detail)
        return 0
    head = (detail.get("head") or {}).get("ref", "?")
    base = (detail.get("base") or {}).get("ref", "?")
    print(f"PR !{detail.get('number', args.number)} [{detail.get('state', '?')}] {head} -> {base}")
    print(f"TITLE: {detail.get('title', '')}")
    if detail.get("html_url"):
        print(f"URL: {detail['html_url']}")
    if "mergeable" in detail:
        print(f"MERGEABLE: {detail['mergeable']}")
    body = (detail.get("body") or "").strip()
    if body:
        print("BODY:")
        print(body)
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


def cmd_issue_comments(args: argparse.Namespace) -> int:
    owner, repo = resolve_repo(args)
    comments = mcp_call(
        "list_issue_comments",
        {"owner": owner, "repo": repo, "issue_number": args.number.lstrip("#")},
    )
    if not isinstance(comments, list):
        print(comments)
        return 0
    if not comments:
        print(f"({owner}/{repo}) Issue #{args.number.lstrip('#')} 暂无评论")
        return 0
    for item in comments:
        user = (item.get("user") or {}).get("login") or (item.get("user") or {}).get("name") or "?"
        created = item.get("created_at", "")
        body = (item.get("body") or "").strip()
        print(f"--- @{user} ({created}) ---")
        print(body)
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
    skip_dirty_check: bool,
    push: bool,
    sync_base: bool,
    dry_run: bool,
    deploy: str | None = None,
    mirror_github: bool = False,
    github_repo: str = DEFAULT_GITHUB_MIRROR_REPO,
) -> int:
    if not title.strip():
        raise McpError("--title 或 --message 不能为空")
    if head == base:
        raise McpError(f"源分支与目标分支相同 ({head})，拒绝操作")

    effective_title = title.strip()
    if base == "main":
        if merge_method != "merge":
            raise McpError(
                "Deploy Protocol v1 要求合并到 main 固定使用 --merge-method merge，避免其他合并方式改写合并提交标题中的 [deploy: ...] 标签"
            )
        effective_title = format_release_title(effective_title, deploy if deploy is not None else "auto")

    if not skip_dirty_check and not dry_run:
        dirty = git_output("status", "--porcelain")
        if dirty:
            raise McpError("工作区存在未提交改动，请传入 --message 自动提交或先提交后再提 PR：\n" + dirty)

    create_params: dict[str, Any] = {
        "owner": owner,
        "repo": repo,
        "title": effective_title,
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
                        "title": f"!<pr_number> {effective_title}",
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
        "title": f"!{pr_number} {effective_title}",
    }
    if issue:
        merge_params["close_related_issue"] = True
    merged = mcp_call("merge_pull", merge_params, req_id=4)
    print(f"PR_MERGED: !{pr_number} ({head} -> {base}, prune={prune_source_branch}) | {merged}")

    if sync_base:
        safe_sync_base(base, head)
    if mirror_github:
        mirror_branch_to_github(base, github_repo=github_repo)
    return 0


def validate_ship_spec(data: dict[str, Any], source: str) -> dict[str, Any]:
    """Strictly validate pr-ship JSON manifest keys and value types before any git/MCP mutation."""
    unknown_keys = sorted(key for key in data if key not in ALLOWED_SHIP_SPEC_KEYS)
    if unknown_keys:
        details: list[str] = []
        for key in unknown_keys:
            hint = MISNAMED_SHIP_SPEC_HINTS.get(key)
            if hint:
                details.append(f"{key!r}（请改用 {hint!r}）")
            else:
                details.append(repr(key))
        allowed = ", ".join(sorted(ALLOWED_SHIP_SPEC_KEYS))
        raise McpError(
            f"发版清单 {source} 包含非法字段: {', '.join(details)}；仅允许字段: {allowed}"
        )

    for key in SHIP_SPEC_BOOL_KEYS:
        if key in data and data[key] is not None and not isinstance(data[key], bool):
            raise McpError(f"发版清单 {source} 字段 {key!r} 必须为布尔值 (true/false)")

    if "stage" in data and data["stage"] is not None:
        stage_val = data["stage"]
        if isinstance(stage_val, list):
            if any(not isinstance(item, str) or not item.strip() for item in stage_val):
                raise McpError(f"发版清单 {source} 字段 'stage' 列表项必须为非空字符串")
        elif not isinstance(stage_val, str) or not stage_val.strip():
            raise McpError(f"发版清单 {source} 字段 'stage' 必须为非空字符串或字符串数组")

    if "merge_method" in data and data["merge_method"] is not None:
        if data["merge_method"] not in {"merge", "squash", "rebase"}:
            raise McpError(f"发版清单 {source} 字段 'merge_method' 仅允许 merge / squash / rebase")

    if "deploy" in data and data["deploy"] is not None:
        parse_deploy_directive(str(data["deploy"]))

    return data


def _load_spec(spec_file: str | None) -> dict[str, Any]:
    target: Path | None = None
    if spec_file:
        target = Path(spec_file)
        if not target.is_file():
            raise McpError(f"找不到发版清单文件: {target}")
    elif DEFAULT_SHIP_SPEC_FILE.is_file():
        target = DEFAULT_SHIP_SPEC_FILE
    else:
        return {}

    try:
        raw = target.read_text(encoding="utf-8")
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise McpError(f"发版清单 {target} 不是合法 JSON: {exc}") from exc

    if not isinstance(data, dict):
        raise McpError(f"发版清单 {target} 内容必须是 JSON 对象")
    return validate_ship_spec(data, str(target))


def cmd_pr_ship(args: argparse.Namespace) -> int:
    spec = _load_spec(args.spec_file)
    owner, repo = resolve_repo(args)

    base = args.base if args.base is not None else str(spec.get("base") or "main")
    branch = args.branch or spec.get("branch")
    message = args.message or spec.get("message") or ""
    stage_paths = args.stage if args.stage else spec.get("stage")
    if isinstance(stage_paths, str):
        stage_paths = [stage_paths]
    stage_all = bool(args.stage_all or spec.get("stage_all"))
    dry_run = bool(args.dry_run or spec.get("dry_run"))
    deploy = args.deploy if args.deploy is not None else spec.get("deploy")
    merge_method = args.merge_method or str(spec.get("merge_method") or "merge")
    title = args.title or spec.get("title") or str(message)

    # 提交前先完成标题与部署指令校验，避免产生脏提交后再失败。
    if not str(title).strip():
        raise McpError("--title 或 --message 不能为空（发版清单请使用 'message' / 'title' 字段）")
    if base == "main":
        if merge_method != "merge":
            raise McpError(
                "Deploy Protocol v1 要求合并到 main 固定使用 --merge-method merge，避免其他合并方式改写合并提交标题中的 [deploy: ...] 标签"
            )
        format_release_title(str(title), str(deploy) if deploy is not None else "auto")

    if branch and not dry_run:
        ensure_branch(str(branch), base=base)

    if message and not dry_run:
        stage_and_commit(
            stage_paths=stage_paths if isinstance(stage_paths, list) else None,
            stage_all=stage_all,
            message=str(message),
        )

    head = args.head or spec.get("head") or (str(branch) if branch else git_output("rev-parse", "--abbrev-ref", "HEAD"))
    body_fallback = ""
    if spec.get("body_file"):
        body_fallback = Path(str(spec["body_file"])).read_text(encoding="utf-8")
    elif spec.get("body"):
        body_fallback = str(spec["body"])
    body = read_body(args, fallback=body_fallback)

    issue = args.issue if args.issue is not None else spec.get("issue")
    no_merge = bool(args.no_merge or spec.get("no_merge"))
    keep_branch = bool(args.keep_branch or spec.get("keep_branch"))
    skip_dirty_check = bool(args.skip_dirty_check or spec.get("skip_dirty_check"))
    push = bool(args.push or spec.get("push"))
    sync_base = bool(args.sync_base or spec.get("sync_base"))
    mirror_github = bool(args.mirror_github or spec.get("mirror_github"))
    github_repo = str(args.github_repo or spec.get("github_repo") or DEFAULT_GITHUB_MIRROR_REPO)

    return _ship_pr(
        owner=owner,
        repo=repo,
        head=str(head),
        base=base,
        title=str(title),
        body=body,
        issue=str(issue) if issue else None,
        merge_method=merge_method,
        no_merge=no_merge,
        prune_source_branch=not keep_branch,
        skip_dirty_check=skip_dirty_check,
        push=push,
        sync_base=sync_base,
        dry_run=dry_run,
        deploy=str(deploy) if deploy is not None else None,
        mirror_github=mirror_github,
        github_repo=github_repo,
    )


def cmd_mirror_github(args: argparse.Namespace) -> int:
    mirror_branch_to_github(args.branch, github_repo=args.github_repo)
    return 0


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
        skip_dirty_check=True,
        push=False,
        sync_base=False,
        dry_run=args.dry_run,
        deploy=args.deploy,
    )


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Gitee 远程 MCP 自动化协作脚本")
    parser.add_argument("--owner", help="仓库所有者（默认从 git origin 自动解析）")
    parser.add_argument("--repo", help="仓库名称（默认从 git origin 自动解析）")
    sub = parser.add_subparsers(dest="command", required=True)

    p_rs = sub.add_parser("repo-status", help="只读输出当前分支、工作区状态与最近 5 条提交")
    p_rs.set_defaults(func=cmd_repo_status)

    p_ws = sub.add_parser("work-start", help="切出或切换工作分支（免去命令行直接写 git checkout）")
    p_ws.add_argument("--branch", required=True, help="目标工作分支名（如 feat/xxx）")
    p_ws.add_argument("--from", dest="from_base", default="main", help="基准分支（默认 main）")
    p_ws.add_argument("--sync", action="store_true", help="切出前先快进同步基准分支")
    p_ws.set_defaults(func=cmd_work_start)

    p_lp = sub.add_parser("list-pulls", help="列出 PR")
    p_lp.add_argument("--state", default="open", choices=["open", "closed", "merged", "all"])
    p_lp.set_defaults(func=cmd_list_pulls)

    p_pd = sub.add_parser("pr-detail", help="查看指定 PR 详情（只读）")
    p_pd.add_argument("--number", type=int, required=True, help="PR 编号")
    p_pd.set_defaults(func=cmd_pr_detail)

    p_li = sub.add_parser("list-issues", help="列出 Issue")
    p_li.add_argument("--state", default="open", choices=["open", "progressing", "closed", "rejected", "all"])
    p_li.set_defaults(func=cmd_list_issues)

    p_icom = sub.add_parser("issue-comments", help="查看指定 Issue 的评论列表（只读）")
    p_icom.add_argument("--number", required=True, help="Issue 编号（如 I12345）")
    p_icom.set_defaults(func=cmd_issue_comments)

    p_ic = sub.add_parser("issue-create", help="创建 Issue")
    p_ic.add_argument("--title", required=True)
    p_ic.add_argument("--body", default="")
    p_ic.add_argument("--body-file")
    p_ic.add_argument("--labels", default="")
    p_ic.add_argument("--dry-run", action="store_true")
    p_ic.set_defaults(func=cmd_issue_create)

    p_ps = sub.add_parser("pr-ship", help="一站式切分支/暂存/提交/推送/提 PR/合并到 main/删远端分支/同步本地基准分支")
    p_ps.add_argument(
        "--spec-file",
        help=f"JSON 协议清单文件路径（未传入且 {DEFAULT_SHIP_SPEC_FILE} 存在时自动读取）",
    )
    p_ps.add_argument("--branch", help="可选：提交前自动创建或切换到指定工作分支")
    p_ps.add_argument("--stage", action="append", help="指定要暂存的文件/目录（可多次传；传 ALL 表示全部暂存）")
    p_ps.add_argument("--stage-all", action="store_true", help="暂存全部工作区改动")
    p_ps.add_argument("-m", "--message", help="提交说明；传入后自动执行暂存并提交，未传 --title 时自动复用为 PR 标题")
    p_ps.add_argument("--title", help="PR 标题（省略时自动复用 --message）")
    p_ps.add_argument("--body", default="")
    p_ps.add_argument("--body-file")
    p_ps.add_argument("--head", help="源分支（默认当前分支或 --branch）")
    p_ps.add_argument("--base", default=None, help="目标分支（默认 main）")
    p_ps.add_argument(
        "--deploy",
        default=None,
        help=f"合并到 main 时的部署指令（默认 auto；允许: {', '.join(DEPLOY_ALLOWED_ACTIONS)}）",
    )
    p_ps.add_argument("--issue", help="关联 Gitee Issue 编号")
    p_ps.add_argument("--merge-method", default=None, choices=["merge", "squash", "rebase"])
    p_ps.add_argument("--no-merge", action="store_true", help="仅创建 PR 不合并")
    p_ps.add_argument("--keep-branch", action="store_true", help="合并后保留远端源分支")
    p_ps.add_argument("--push", action="store_true", help="提交 PR 前通过瞬时 HTTP 认证头自动推送源分支")
    p_ps.add_argument("--sync-base", action="store_true", help="合并后安全快进同步本地目标分支并清理已合入的本地特性分支")
    p_ps.add_argument("--allow-main", action="store_true", help="兼容参数（默认已直接基于 main 提 PR 合并）")
    p_ps.add_argument("--skip-dirty-check", action="store_true")
    p_ps.add_argument("--mirror-github", action="store_true", help="合并后同步推送目标分支至 GitHub 镜像仓库并输出 Actions 链接")
    p_ps.add_argument("--github-repo", default=None, help=f"GitHub 镜像仓库（默认 {DEFAULT_GITHUB_MIRROR_REPO}）")
    p_ps.add_argument("--dry-run", action="store_true")
    p_ps.set_defaults(func=cmd_pr_ship)

    p_mg = sub.add_parser("mirror-github", help="将指定 Gitee 远端分支同步推送至 GitHub 镜像仓库")
    p_mg.add_argument("--branch", default="android", help="要镜像推送的分支名（默认 android）")
    p_mg.add_argument("--github-repo", default=DEFAULT_GITHUB_MIRROR_REPO, help=f"GitHub 镜像仓库（默认 {DEFAULT_GITHUB_MIRROR_REPO}）")
    p_mg.set_defaults(func=cmd_mirror_github)

    p_rm = sub.add_parser("release-main", help="兼容命令：将 dev 合并到 main（保留 dev 分支，自动写入 [deploy: ...] 标签）")
    p_rm.add_argument("--title", required=True)
    p_rm.add_argument("--body", default="")
    p_rm.add_argument("--body-file")
    p_rm.add_argument(
        "--deploy",
        default="auto",
        help=f"部署指令（默认 auto；允许: {', '.join(DEPLOY_ALLOWED_ACTIONS)}；多动作用逗号分隔，auto/skip 只能单独使用）",
    )
    p_rm.add_argument(
        "--merge-method",
        default="merge",
        choices=["merge", "squash", "rebase"],
        help="合并方式（Deploy Protocol v1 固定为 merge）",
    )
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
