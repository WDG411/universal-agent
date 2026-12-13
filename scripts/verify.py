#!/usr/bin/env python3
"""Read-only local verification CLI for agent-react v2 (All-Rust backend + React Web).

Subcommands:
  - contracts: validate Protobuf files via protoc, OpenAPI contract, and SQL migration presence
  - rust:      run RUSTFLAGS="-D warnings" cargo test --workspace --offline
  - frontend:  run npx tsc -b, npx eslint src -f json, and npm test -- --run
  - all:       run contracts, rust, and frontend verification suites sequentially
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

REPO_ROOT = Path(__file__).resolve().parent.parent
CONTRACTS_DIR = REPO_ROOT / "contracts"
PROTO_ROOT = CONTRACTS_DIR / "proto"
OPENAPI_FILE = CONTRACTS_DIR / "openapi.yaml"
MIGRATION_FILE = REPO_ROOT / "deploy" / "migrations" / "001_v2_schema.sql"
FRONTEND_DIR = REPO_ROOT / "frontend"


def run_step(
    label: str,
    cmd: list[str],
    *,
    cwd: Path,
    extra_env: dict[str, str] | None = None,
) -> int:
    print(f"==> [{label}] {' '.join(cmd)}", flush=True)
    env = os.environ.copy()
    if extra_env:
        env.update(extra_env)
    proc = subprocess.run(cmd, cwd=str(cwd), env=env, check=False)
    if proc.returncode != 0:
        print(f"FAIL [{label}] exit={proc.returncode}", file=sys.stderr, flush=True)
    return proc.returncode


def verify_contracts() -> int:
    if not OPENAPI_FILE.is_file():
        print(f"ERROR: OpenAPI contract missing: {OPENAPI_FILE}", file=sys.stderr)
        return 1
    content = OPENAPI_FILE.read_text(encoding="utf-8")
    if "openapi:" not in content or "/health:" not in content:
        print("ERROR: contracts/openapi.yaml missing required openapi/health sections", file=sys.stderr)
        return 1
    if not MIGRATION_FILE.is_file():
        print(f"ERROR: PostgreSQL migration missing: {MIGRATION_FILE}", file=sys.stderr)
        return 1
    proto_files = sorted(str(p.relative_to(PROTO_ROOT)) for p in PROTO_ROOT.rglob("*.proto"))
    if not proto_files:
        print(f"ERROR: no .proto files found under {PROTO_ROOT}", file=sys.stderr)
        return 1
    with tempfile.NamedTemporaryFile(suffix=".pb") as tmp:
        cmd = ["protoc", f"-I{PROTO_ROOT}", f"--descriptor_set_out={tmp.name}", *proto_files]
        return run_step("contracts:protoc", cmd, cwd=REPO_ROOT)


def verify_rust() -> int:
    return run_step(
        "rust:cargo-test-workspace",
        ["cargo", "test", "--workspace", "--offline"],
        cwd=REPO_ROOT,
        extra_env={"RUSTFLAGS": "-D warnings"},
    )


def run_frontend_eslint() -> int:
    cmd = ["npx", "eslint", "src", "-f", "json"]
    print(f"==> [frontend:eslint] {' '.join(cmd)}", flush=True)
    proc = subprocess.run(cmd, cwd=str(FRONTEND_DIR), capture_output=True, text=True, check=False)
    raw = proc.stdout.strip()
    if not raw.startswith("["):
        if proc.stdout:
            print(proc.stdout, flush=True)
        if proc.stderr:
            print(proc.stderr, file=sys.stderr, flush=True)
        return proc.returncode or 1
    results = json.loads(raw)
    errors = sum(
        1 for f in results for m in f.get("messages", []) if int(m.get("severity", 0)) >= 2
    )
    warnings = sum(
        1 for f in results for m in f.get("messages", []) if int(m.get("severity", 0)) == 1
    )
    print(f"    eslint summary: {errors} errors, {warnings} warnings", flush=True)
    return 1 if errors > 0 or proc.returncode > 1 else 0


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


def main() -> int:
    parser = argparse.ArgumentParser(description="agent-react v2 本地只读验证工具")
    parser.add_argument(
        "target",
        choices=("contracts", "rust", "frontend", "all"),
        help="要校验的模块",
    )
    args = parser.parse_args()
    steps = {
        "contracts": [verify_contracts],
        "rust": [verify_rust],
        "frontend": [verify_frontend],
        "all": [verify_contracts, verify_rust, verify_frontend],
    }[args.target]
    for fn in steps:
        rc = fn()
        if rc != 0:
            return rc
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
