#!/usr/bin/env python3
"""Unified deterministic CLI for agent-react Android client (repo-android).

Subcommands:
  - status      : Show branch, git status, recent commits, and diff stat.
  - files       : List Kotlin source and unit test files.
  - scan-api    : Scan all backend API paths invoked by the Android client.
  - branch      : Fetch origin/android and create a fresh feature branch.
  - test        : Run JVM unit tests (:app:testDebugUnitTest) with JUnit XML summary.
  - verify      : Run full local verification (unit tests + assembleDebug or assembleRelease).
  - ship        : Run verify preflight, then ship PR to `android` + mirror to GitHub via gitee_mcp.py.
  - ci-status   : Query latest GitHub Actions Android Release APK runs.
  - ci-log      : Inspect job/step conclusions and failed step details for a GitHub Actions run.
"""

from __future__ import annotations

import argparse
import glob
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.request
import xml.etree.ElementTree as ET

REPO_ROOT = Path(__file__).resolve().parent.parent
ANDROID_DIR = REPO_ROOT / "android"
DEFAULT_SDK_DIR = Path.home() / "android-sdk"
DEFAULT_SPEC_FILE = REPO_ROOT / ".agent-tmp" / "ship.json"
DEFAULT_MCP_SCRIPT = REPO_ROOT.parent / "repo" / "scripts" / "gitee_mcp.py"
GITHUB_TOKEN_FILE = Path.home() / ".config" / "github_token"
GITHUB_REPO = "WDG411/universal-agent"
USER_AGENT = "Mozilla/5.0 (compatible; Google-Agent; +https://developers.google.com/crawling/docs/crawlers-fetchers/google-agent)"

API_PATH_RE = re.compile(r'"(/[a-z][a-zA-Z0-9_./:{}$-]*)"')


def _android_env() -> dict[str, str]:
    env = os.environ.copy()
    if not env.get("ANDROID_HOME") and DEFAULT_SDK_DIR.is_dir():
        env["ANDROID_HOME"] = str(DEFAULT_SDK_DIR)
    if not env.get("ANDROID_SDK_ROOT") and env.get("ANDROID_HOME"):
        env["ANDROID_SDK_ROOT"] = env["ANDROID_HOME"]
    return env


def _run(cmd: list[str], *, cwd: Path = REPO_ROOT, env: dict[str, str] | None = None) -> int:
    print(f"==> {' '.join(cmd)}", flush=True)
    proc = subprocess.run(cmd, cwd=str(cwd), env=env, check=False)
    return proc.returncode


def _github_get_json(path: str) -> dict:
    if not GITHUB_TOKEN_FILE.is_file():
        raise FileNotFoundError(f"GitHub token file missing: {GITHUB_TOKEN_FILE}")
    token = GITHUB_TOKEN_FILE.read_text(encoding="utf-8").strip()
    url = f"https://api.github.com/repos/{GITHUB_REPO}{path}"
    req = urllib.request.Request(
        url,
        headers={
            "Authorization": f"Bearer {token}",
            "Accept": "application/vnd.github+json",
            "User-Agent": USER_AGENT,
        },
    )
    with urllib.request.urlopen(req, timeout=20) as resp:
        return json.loads(resp.read().decode("utf-8"))


def _summarize_junit() -> tuple[int, int, int, int, int]:
    pattern = str(ANDROID_DIR / "app" / "build" / "test-results" / "testDebugUnitTest" / "TEST-*.xml")
    files = sorted(glob.glob(pattern))
    total = failures = errors = skipped = 0
    for f in files:
        root = ET.parse(f).getroot()
        total += int(root.attrib.get("tests", 0))
        failures += int(root.attrib.get("failures", 0))
        errors += int(root.attrib.get("errors", 0))
        skipped += int(root.attrib.get("skipped", 0))
    return len(files), total, failures, errors, skipped


def cmd_status(_args: argparse.Namespace) -> int:
    _run(["git", "status", "-sb"])
    _run(["git", "log", "-n", "5", "--oneline"])
    return _run(["git", "diff", "--stat"])


def cmd_files(args: argparse.Namespace) -> int:
    base = ANDROID_DIR / "app" / "src" / args.scope
    if not base.is_dir():
        print(f"ERROR: directory not found: {base}", file=sys.stderr)
        return 1
    for p in sorted(base.rglob("*.kt")):
        print(p.relative_to(REPO_ROOT))
    return 0


def cmd_scan_api(_args: argparse.Namespace) -> int:
    roots = [
        ANDROID_DIR / "app" / "src" / "main" / "java" / "com" / "agentreact" / "android" / "data" / "repository",
        ANDROID_DIR / "app" / "src" / "main" / "java" / "com" / "agentreact" / "android" / "core" / "update",
        ANDROID_DIR / "app" / "src" / "main" / "java" / "com" / "agentreact" / "android" / "voice",
    ]
    hits: list[str] = []
    for root in roots:
        if not root.is_dir():
            continue
        for kt in sorted(root.rglob("*.kt")):
            rel = kt.relative_to(REPO_ROOT)
            for idx, line in enumerate(kt.read_text(encoding="utf-8").splitlines(), start=1):
                if any(m in line for m in ("getJson", "postJson", "postRawJson", "patchJson", "patchRawJson", "deleteJson", "deleteNoContent", "postNoContent", "postMultipartJson", "postForBytes", "apiUrl(", "buildAuthorized", "path =")):
                    for match in API_PATH_RE.findall(line):
                        if not match.startswith(("/audio", "/application", "/text")):
                            hits.append(f"{rel}:{idx}: {match}")
    for h in sorted(set(hits)):
        print(h)
    return 0


def cmd_branch(args: argparse.Namespace) -> int:
    if DEFAULT_MCP_SCRIPT.is_file():
        sys.path.insert(0, str(DEFAULT_MCP_SCRIPT.parent))
        try:
            import gitee_mcp  # type: ignore
            old_cwd = os.getcwd()
            os.chdir(str(REPO_ROOT))
            try:
                gitee_mcp._git_fetch_origin_with_token("android")
            finally:
                os.chdir(old_cwd)
            return _run(["git", "checkout", "-b", args.name, "FETCH_HEAD"])
        except Exception as exc:
            print(f"WARN: token fetch fallback ({exc})", file=sys.stderr)
    rc = _run(["git", "fetch", "origin", "android"])
    if rc != 0:
        return rc
    return _run(["git", "checkout", "-b", args.name, "origin/android"])


def cmd_test(_args: argparse.Namespace) -> int:
    rc = _run(["./gradlew", "testDebugUnitTest", "--no-daemon"], cwd=ANDROID_DIR, env=_android_env())
    suites, total, failures, errors, skipped = _summarize_junit()
    print(f"JUnit: {suites} suites, {total} tests, {failures} failures, {errors} errors, {skipped} skipped", flush=True)
    return rc


def cmd_verify(args: argparse.Namespace) -> int:
    task = ":app:assembleRelease" if args.release else ":app:assembleDebug"
    rc = _run(
        ["./gradlew", "testDebugUnitTest", task, "--no-daemon"],
        cwd=ANDROID_DIR,
        env=_android_env(),
    )
    suites, total, failures, errors, skipped = _summarize_junit()
    print(f"JUnit: {suites} suites, {total} tests, {failures} failures, {errors} errors, {skipped} skipped", flush=True)
    return rc


def cmd_ship(args: argparse.Namespace) -> int:
    spec_path = Path(args.spec_file).resolve() if args.spec_file else DEFAULT_SPEC_FILE
    if not spec_path.is_file():
        print(f"ERROR: ship spec file not found: {spec_path}", file=sys.stderr)
        return 1
    if not args.skip_verify:
        rc = cmd_verify(argparse.Namespace(release=False))
        if rc != 0:
            return rc
    mcp_script = DEFAULT_MCP_SCRIPT if DEFAULT_MCP_SCRIPT.is_file() else (REPO_ROOT / "scripts" / "gitee_mcp.py")
    return _run([sys.executable, str(mcp_script), "pr-ship", "--spec-file", str(spec_path)])


def cmd_ci_status(args: argparse.Namespace) -> int:
    data = _github_get_json(f"/actions/runs?branch=android&per_page={args.limit}")
    for run in data.get("workflow_runs", [])[: args.limit]:
        print(
            f"Run #{run['run_number']} id={run['id']} status={run['status']} "
            f"conclusion={run['conclusion']} sha={run['head_sha'][:7]} url={run['html_url']}"
        )
    return 0


def cmd_ci_log(args: argparse.Namespace) -> int:
    run_id = args.run_id
    if not run_id:
        runs = _github_get_json("/actions/runs?branch=android&per_page=1").get("workflow_runs", [])
        if not runs:
            print("No runs found")
            return 1
        run_id = str(runs[0]["id"])
    jobs = _github_get_json(f"/actions/runs/{run_id}/jobs").get("jobs", [])
    for job in jobs:
        print(f"Job: {job['name']} | status={job['status']} | conclusion={job['conclusion']}")
        for step in job.get("steps", []):
            if step.get("conclusion") not in ("success", "skipped"):
                print(f"  [!] Step {step['number']}: {step['name']} -> {step['conclusion']}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="agent-react Android 统一封装 CLI")
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("status", help="查看分支、状态、最近提交与变更统计")

    p_files = sub.add_parser("files", help="列出 Kotlin 源文件或单测文件")
    p_files.add_argument("scope", nargs="?", default="main", choices=("main", "test"))

    sub.add_parser("scan-api", help="扫描 Android 客户端调用的全部后端接口路径")

    p_br = sub.add_parser("branch", help="从最新 origin/android 切出特性分支")
    p_br.add_argument("name", help="新分支名")

    sub.add_parser("test", help="运行 JVM 单元测试并输出 JUnit 汇总")

    p_ver = sub.add_parser("verify", help="运行单元测试并编译 Debug/Release APK")
    p_ver.add_argument("--release", action="store_true", help="编译 Release APK")

    p_ship = sub.add_parser("ship", help="本地验证后合并 PR 至 android 并同步 GitHub")
    p_ship.add_argument("--spec-file", default=None, help="发版清单路径（默认 .agent-tmp/ship.json）")
    p_ship.add_argument("--skip-verify", action="store_true", help="已验证通过时跳过重复构建")

    p_ci = sub.add_parser("ci-status", help="查询 GitHub Actions Android 构建任务状态")
    p_ci.add_argument("--limit", type=int, default=3, help="返回最近条数")

    p_log = sub.add_parser("ci-log", help="查询 GitHub Actions 失败 Job/Step 摘要")
    p_log.add_argument("run_id", nargs="?", default=None, help="Run ID（默认最新一次）")

    args = parser.parse_args()
    handlers = {
        "status": cmd_status,
        "files": cmd_files,
        "scan-api": cmd_scan_api,
        "branch": cmd_branch,
        "test": cmd_test,
        "verify": cmd_verify,
        "ship": cmd_ship,
        "ci-status": cmd_ci_status,
        "ci-log": cmd_ci_log,
    }
    return handlers[args.command](args)


if __name__ == "__main__":
    raise SystemExit(main())
