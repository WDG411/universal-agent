"""验证轻量级 PostgreSQL 增量迁移脚本 scripts/db_migrate.py 的扫描、校验和防篡改与事务执行逻辑。"""

from contextlib import contextmanager
import importlib.util
from pathlib import Path
from typing import Any

import pytest

SCRIPT_PATH = Path(__file__).resolve().parents[2] / "scripts" / "db_migrate.py"
_spec = importlib.util.spec_from_file_location("db_migrate", SCRIPT_PATH)
assert _spec is not None and _spec.loader is not None
db_migrate = importlib.util.module_from_spec(_spec)
import sys
sys.modules["db_migrate"] = db_migrate
_spec.loader.exec_module(db_migrate)


class _FakeResult:
    def __init__(self, rows: list[tuple[Any, ...]]) -> None:
        self._rows = rows

    def fetchall(self) -> list[tuple[Any, ...]]:
        return list(self._rows)


class _FakeConn:
    def __init__(self) -> None:
        self.applied: dict[str, str] = {}
        self.executed_sql: list[str] = []

    @contextmanager
    def transaction(self):
        snapshot = dict(self.applied)
        try:
            yield
        except Exception:
            self.applied = snapshot
            raise

    def execute(self, sql: str, params: tuple[Any, ...] | None = None) -> _FakeResult:
        text = sql.strip()
        if text.startswith("SELECT version, checksum FROM system.schema_migrations"):
            return _FakeResult(sorted(self.applied.items()))
        if text.startswith("INSERT INTO system.schema_migrations") and params is not None:
            self.applied[str(params[0])] = str(params[1])
            return _FakeResult([])
        if "CREATE TABLE IF NOT EXISTS system.schema_migrations" in text:
            return _FakeResult([])
        self.executed_sql.append(text)
        return _FakeResult([])


def test_discover_and_apply_migrations_in_order(tmp_path: Path) -> None:
    (tmp_path / "002_second.sql").write_text("SELECT 2;", encoding="utf-8")
    (tmp_path / "001_first.sql").write_text("SELECT 1;", encoding="utf-8")
    (tmp_path / "README.md").write_text("ignored", encoding="utf-8")

    files = db_migrate.discover_migrations(tmp_path)
    assert [f.version for f in files] == ["001_first", "002_second"]

    conn = _FakeConn()
    # dry-run 不写入数据库
    preview = db_migrate.apply_pending_migrations(conn, files, dry_run=True)
    assert preview == ["001_first", "002_second"]
    assert conn.applied == {}

    # 正式执行按顺序落库
    applied_now = db_migrate.apply_pending_migrations(conn, files, dry_run=False)
    assert applied_now == ["001_first", "002_second"]
    assert conn.executed_sql == ["SELECT 1;", "SELECT 2;"]

    # 重复执行幂等跳过
    again = db_migrate.apply_pending_migrations(conn, files, dry_run=False)
    assert again == []

    # 篡改已执行的迁移文件必须报错拦截
    (tmp_path / "001_first.sql").write_text("SELECT 999;", encoding="utf-8")
    tampered = db_migrate.discover_migrations(tmp_path)
    with pytest.raises(db_migrate.MigrationError, match="已被修改"):
        db_migrate.apply_pending_migrations(conn, tampered, dry_run=False)


def test_discover_rejects_invalid_migration_filename(tmp_path: Path) -> None:
    (tmp_path / "bad-name.sql").write_text("SELECT 1;", encoding="utf-8")
    with pytest.raises(db_migrate.MigrationError, match="命名不符合规范"):
        db_migrate.discover_migrations(tmp_path)
