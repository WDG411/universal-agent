#!/usr/bin/env python3
"""轻量级 PostgreSQL SQL 增量迁移执行器。

设计目标：
- 基线（deploy/postgres/init/01-schema.sql）用于全新空库初始化；
- 后续所有表结构改动按编号追加到 deploy/postgres/migrations/NNN_desc.sql；
- 已执行的版本号与 SHA-256 校验和记录在 system.schema_migrations，单文件事务执行、失败回滚；
- 支持 status / up [--dry-run] / mark-applied，兼顾本地开发重置与线上无损跨版本追平。
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from hashlib import sha256
import os
from pathlib import Path
import re
import sys
from typing import Any
from urllib.parse import quote_plus

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_MIGRATIONS_DIR = REPO_ROOT / "deploy" / "postgres" / "migrations"
DEFAULT_ENV_FILE = REPO_ROOT / "backend" / ".env"
MIGRATION_NAME_RE = re.compile(r"^(\d{3,}_[a-z0-9_]+)\.sql$")

ENSURE_MIGRATIONS_TABLE_SQL = """
CREATE SCHEMA IF NOT EXISTS system;
CREATE TABLE IF NOT EXISTS system.schema_migrations (
    version varchar(120) PRIMARY KEY,
    checksum varchar(64) NOT NULL,
    applied_at timestamptz NOT NULL DEFAULT now()
);
"""


class MigrationError(RuntimeError):
    """Raised when migration validation or SQL execution fails."""


@dataclass(frozen=True, slots=True)
class MigrationFile:
    version: str
    path: Path
    sql: str
    checksum: str


def compute_checksum(content: str) -> str:
    normalized = content.replace("\r\n", "\n")
    return sha256(normalized.encode("utf-8")).hexdigest()


def discover_migrations(migrations_dir: Path) -> list[MigrationFile]:
    """扫描迁移目录并按文件名升序返回所有合规的 SQL 迁移文件。"""
    if not migrations_dir.exists():
        return []
    files: list[MigrationFile] = []
    for entry in sorted(migrations_dir.iterdir(), key=lambda p: p.name):
        if not entry.is_file() or entry.suffix.lower() != ".sql":
            continue
        match = MIGRATION_NAME_RE.match(entry.name)
        if not match:
            raise MigrationError(
                f"迁移文件命名不符合规范 ({entry.name})，要求格式如 001_add_feature.sql（小写字母、数字、下划线）"
            )
        sql = entry.read_text(encoding="utf-8")
        files.append(
            MigrationFile(
                version=match.group(1),
                path=entry,
                sql=sql,
                checksum=compute_checksum(sql),
            )
        )
    return files


def _load_env_file(path: Path) -> dict[str, str]:
    values: dict[str, str] = {}
    if not path.is_file():
        return values
    for raw_line in path.read_text(encoding="utf-8").splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, value = line.split("=", 1)
        key = key.strip()
        value = value.strip().strip('"').strip("'")
        if key:
            values[key] = value
    return values


def resolve_dsn(explicit_dsn: str | None = None, env_file: Path = DEFAULT_ENV_FILE) -> str:
    if explicit_dsn and explicit_dsn.strip():
        return explicit_dsn.strip()
    merged = _load_env_file(env_file)
    merged.update(os.environ)
    host = merged.get("DB_HOST", "127.0.0.1")
    port = merged.get("DB_PORT", "5432")
    name = merged.get("DB_NAME", "learn_agent")
    user = merged.get("INFRA_USER", "agent")
    password = merged.get("INFRA_PASSWORD", "agent_dev_pass")
    user_enc = quote_plus(user)
    pass_enc = quote_plus(password)
    auth = f"{user_enc}:{pass_enc}" if password else user_enc
    return f"postgresql://{auth}@{host}:{port}/{name}"


def fetch_applied_migrations(conn: Any) -> dict[str, str]:
    """返回 {version: checksum} 字典；若版本表不存在则自动创建。"""
    with conn.transaction():
        conn.execute(ENSURE_MIGRATIONS_TABLE_SQL)
    rows = conn.execute(
        "SELECT version, checksum FROM system.schema_migrations ORDER BY version ASC"
    ).fetchall()
    return {str(version): str(checksum) for version, checksum in rows}


def verify_checksums(migrations: list[MigrationFile], applied: dict[str, str]) -> None:
    """校验已执行迁移文件内容未被篡改，防止线上与仓库漂移。"""
    for item in migrations:
        recorded = applied.get(item.version)
        if recorded is not None and recorded != item.checksum:
            raise MigrationError(
                f"迁移文件 {item.path.name} 已被修改（已记录校验和 {recorded[:12]}，当前 {item.checksum[:12]}）；"
                "已上线迁移不可修改，请新增下一个编号的迁移文件。"
            )


def apply_pending_migrations(
    conn: Any,
    migrations: list[MigrationFile],
    *,
    dry_run: bool = False,
) -> list[str]:
    """按顺序执行所有待应用迁移，单文件独立事务，返回本次执行的版本列表。"""
    applied = fetch_applied_migrations(conn)
    verify_checksums(migrations, applied)
    pending = [m for m in migrations if m.version not in applied]
    if not pending:
        print("DB_UP_TO_DATE: 当前数据库已是最新版本，无待执行迁移")
        return []

    executed: list[str] = []
    for item in pending:
        if dry_run:
            print(f"[DRY-RUN] PENDING: {item.version} ({item.path.name})")
            executed.append(item.version)
            continue
        with conn.transaction():
            conn.execute(item.sql)
            conn.execute(
                "INSERT INTO system.schema_migrations (version, checksum) VALUES (%s, %s)",
                (item.version, item.checksum),
            )
        print(f"APPLIED: {item.version}")
        executed.append(item.version)
    return executed


def cmd_status(conn: Any, migrations: list[MigrationFile]) -> int:
    applied = fetch_applied_migrations(conn)
    verify_checksums(migrations, applied)
    if not migrations:
        print(f"当前迁移目录无增量文件（数据库已记录 {len(applied)} 条迁移）")
        return 0
    for item in migrations:
        tag = "APPLIED" if item.version in applied else "PENDING"
        print(f"[{tag}] {item.version} ({item.path.name})")
    return 0


def cmd_mark_applied(conn: Any, migrations: list[MigrationFile], version: str) -> int:
    applied = fetch_applied_migrations(conn)
    target = next((m for m in migrations if m.version == version), None)
    checksum = target.checksum if target is not None else compute_checksum(version)
    if version in applied:
        print(f"ALREADY_RECORDED: {version}")
        return 0
    with conn.transaction():
        conn.execute(
            "INSERT INTO system.schema_migrations (version, checksum) VALUES (%s, %s)",
            (version, checksum),
        )
    print(f"MARKED_APPLIED: {version}")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="agent-react PostgreSQL 增量迁移执行器")
    parser.add_argument("--dsn", help="显式指定 PostgreSQL 连接串（默认读取 backend/.env 或环境变量）")
    parser.add_argument("--env-file", type=Path, default=DEFAULT_ENV_FILE, help="环境变量文件路径")
    parser.add_argument("--dir", dest="migrations_dir", type=Path, default=DEFAULT_MIGRATIONS_DIR, help="迁移 SQL 目录")

    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("status", help="查看已应用与待执行的迁移清单")

    p_up = sub.add_parser("up", help="按顺序执行全部待应用迁移")
    p_up.add_argument("--dry-run", action="store_true", help="仅预览待执行迁移，不写入数据库")

    p_mark = sub.add_parser("mark-applied", help="将指定版本号登记为已执行（用于已有基线库对齐）")
    p_mark.add_argument("--version", required=True, help="迁移版本号（如 001_add_feature）")
    return parser


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()
    try:
        migrations = discover_migrations(args.migrations_dir)
        dsn = resolve_dsn(args.dsn, env_file=args.env_file)
        import psycopg

        with psycopg.connect(dsn) as conn:
            if args.command == "status":
                return cmd_status(conn, migrations)
            if args.command == "up":
                apply_pending_migrations(conn, migrations, dry_run=args.dry_run)
                return 0
            if args.command == "mark-applied":
                return cmd_mark_applied(conn, migrations, args.version)
            return 1
    except MigrationError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    except Exception as exc:
        print(f"ERROR: 数据库迁移失败: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
