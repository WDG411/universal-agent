#!/usr/bin/env python3
"""Read-only local verification CLI for agent-react (stdlib-only).

Subcommands:
  - backend:  auto-load backend/.env.example, skip live-Postgres integration tests,
              run python3 -m compileall -q app and pytest
  - frontend: run npx tsc -b, npx eslint src, and npm test -- --run
  - all:      run backend and frontend checks sequentially
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

REPO_ROOT = Path(__file__).resolve().parent.parent
BACKEND_DIR = REPO_ROOT / "backend"
FRONTEND_DIR = REPO_ROOT / "frontend"
ENV_EXAMPLE_PATH = BACKEND_DIR / ".env.example"

# Live-Postgres test suites that require a running PostgreSQL instance and are
# ignored during offline/sandbox verification unless --include-live-db is passed.
LIVE_POSTGRES_TEST_FILES = (
    "tests/test_voice_api.py",
    "tests/test_model_console.py",
    "tests/test_auth_sessions.py",
    "tests/test_database_schema.py",
    "tests/test_ingestion_leases.py",
    "tests/test_title_generator.py",
    "tests/test_phase1_smoke.py",
    "tests/test_rag_knowledge.py",
)


def load_env_example(path: Path) -> dict[str, str]:
    """Parse KEY=VALUE pairs from backend/.env.example without mutating existing env."""
    env = os.environ.copy()
    if not path.is_file():
        return env
    for raw_line in path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        key = key.strip()
        if not key or key in env:
            continue
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in {"'", '"'}:
            value = value[1:-1]
        env[key] = value
    return env


def run_step(label: str, cmd: list[str], *, cwd: Path, env: dict[str, str] | None = None) -> int:
    print(f"==> [{label}] {' '.join(cmd)}", flush=True)
    proc = subprocess.run(cmd, cwd=str(cwd), env=env, check=False)
    if proc.returncode != 0:
        print(f"FAIL [{label}] exit={proc.returncode}", file=sys.stderr, flush=True)
    return proc.returncode


def run_frontend_eslint() -> int:
    """Run ESLint with JSON formatter so Node 18..22+ never crashes on stylish util.styleText."""
    cmd = ["npx", "eslint", "src", "-f", "json"]
    print(f"==> [frontend:eslint] {' '.join(cmd)}", flush=True)
    proc = subprocess.run(cmd, cwd=str(FRONTEND_DIR), capture_output=True, text=True, check=False)
    raw = proc.stdout.strip()
    if not raw.startswith("["):
        if proc.stdout:
            print(proc.stdout, flush=True)
        if proc.stderr:
            print(proc.stderr, file=sys.stderr, flush=True)
        print(f"FAIL [frontend:eslint] exit={proc.returncode}", file=sys.stderr, flush=True)
        return proc.returncode or 1

    results = json.loads(raw)
    total_errors = 0
    total_warnings = 0
    for file_result in results:
        rel_path = file_result.get("filePath", "")
        try:
            rel_path = str(Path(rel_path).relative_to(FRONTEND_DIR))
        except ValueError:
            pass
        for msg in file_result.get("messages", []):
            severity = int(msg.get("severity", 0))
            if severity >= 2:
                total_errors += 1
                level = "error"
            else:
                total_warnings += 1
                level = "warning"
            line = msg.get("line", 0)
            col = msg.get("column", 0)
            rule = msg.get("ruleId") or "unknown"
            text = str(msg.get("message", "")).splitlines()[0]
            print(f"  {rel_path}:{line}:{col} [{level}] {rule}: {text}", flush=True)

    print(f"    eslint summary: {total_errors} errors, {total_warnings} warnings", flush=True)
    if total_errors > 0 or proc.returncode > 1:
        print(f"FAIL [frontend:eslint] errors={total_errors} exit={proc.returncode}", file=sys.stderr, flush=True)
        return 1
    return 0


def verify_backend(*, include_live_db: bool = False) -> int:
    if not BACKEND_DIR.is_dir():
        print(f"ERROR: backend directory not found: {BACKEND_DIR}", file=sys.stderr)
        return 1
    env = load_env_example(ENV_EXAMPLE_PATH)
    rc = run_step("backend:compileall", [sys.executable, "-m", "compileall", "-q", "app"], cwd=BACKEND_DIR, env=env)
    if rc != 0:
        return rc

    pytest_cmd = [sys.executable, "-m", "pytest", "-q"]
    if not include_live_db:
        for test_file in LIVE_POSTGRES_TEST_FILES:
            pytest_cmd.append(f"--ignore={test_file}")
    return run_step("backend:pytest", pytest_cmd, cwd=BACKEND_DIR, env=env)


def verify_frontend() -> int:
    if not FRONTEND_DIR.is_dir():
        print(f"ERROR: frontend directory not found: {FRONTEND_DIR}", file=sys.stderr)
        return 1
    rc = run_step("frontend:tsc", ["npx", "tsc", "-b"], cwd=FRONTEND_DIR)
    if rc != 0:
        return rc
    rc = run_frontend_eslint()
    if rc != 0:
        return rc
    return run_step("frontend:vitest", ["npm", "test", "--", "--run"], cwd=FRONTEND_DIR)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="agent-react 只读本地验证工具（纯标准库）")
    sub = parser.add_subparsers(dest="target", required=True)

    p_be = sub.add_parser("backend", help="校验后端字节码编译与离线 pytest 用例")
    p_be.add_argument("--include-live-db", action="store_true", help="包含需要实时 PostgreSQL 的用例")

    sub.add_parser("frontend", help="校验前端 TypeScript、ESLint 与 Vitest")

    p_all = sub.add_parser("all", help="依次校验后端与前端")
    p_all.add_argument("--include-live-db", action="store_true", help="包含需要实时 PostgreSQL 的用例")
    return parser


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()
    include_live_db = bool(getattr(args, "include_live_db", False))

    if args.target == "backend":
        return verify_backend(include_live_db=include_live_db)
    if args.target == "frontend":
        return verify_frontend()
    if args.target == "all":
        rc = verify_backend(include_live_db=include_live_db)
        if rc != 0:
            return rc
        return verify_frontend()
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
