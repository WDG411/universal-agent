#!/usr/bin/env python3
"""系统数据基线种子导出/导入工具（发信邮箱池 + 初始管理员账号）。

设计目标：
- 将含敏感凭证的系统级数据（system.mail_accounts、初始管理员账号）与 Git 仓库隔离；
- export：从当前数据库解密导出发信邮箱与管理员元数据至 deploy/postgres/seed/system_seed.local.json（已加入 .gitignore）；
- apply：在新环境（本地重置或线上首次部署）用当前环境的 MODEL_API_KEY_ENCRYPTION_SECRET 重新加密并幂等写入，
  彻底避免旧密文跨环境解密失败与授权码泄露风险。
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import sys
from typing import Any
from urllib.parse import quote_plus

REPO_ROOT = Path(__file__).resolve().parents[1]
BACKEND_DIR = REPO_ROOT / "backend"
DEFAULT_SEED_FILE = REPO_ROOT / "deploy" / "postgres" / "seed" / "system_seed.local.json"
DEFAULT_ENV_FILE = BACKEND_DIR / ".env"

if str(BACKEND_DIR) not in sys.path:
    sys.path.insert(0, str(BACKEND_DIR))


class SeedError(RuntimeError):
    """Raised when seed file validation or database operation fails."""


@dataclass(frozen=True, slots=True)
class MailAccountSeed:
    name: str
    smtp_host: str
    smtp_port: int
    use_tls: bool
    username: str
    password: str
    from_email: str
    from_name: str = "Universal Agent"
    enabled: bool = True
    priority: int = 100


@dataclass(frozen=True, slots=True)
class AdminUserSeed:
    username: str
    email: str
    password: str = ""
    password_hash: str = ""
    status: str = "active"


@dataclass(frozen=True, slots=True)
class SystemSeedBundle:
    admin_users: list[AdminUserSeed]
    mail_accounts: list[MailAccountSeed]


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
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
            value = value[1:-1]
        values[key] = value
    return values


def resolve_database_url(explicit_url: str | None = None, env_file: Path = DEFAULT_ENV_FILE) -> str:
    if explicit_url:
        return explicit_url.replace("postgresql+asyncpg://", "postgresql://", 1)

    file_env = _load_env_file(env_file)

    def _get(key: str, default: str) -> str:
        return os.environ.get(key) or file_env.get(key) or default

    host = _get("DB_HOST", "localhost")
    port = _get("DB_PORT", "5432")
    user = quote_plus(_get("DB_USER", "learn_agent"))
    password = quote_plus(_get("DB_PASSWORD", "learn_agent_dev"))
    name = _get("DB_NAME", "learn_agent")
    return f"postgresql://{user}:{password}@{host}:{port}/{name}"


def parse_seed_bundle(raw: dict[str, Any]) -> SystemSeedBundle:
    """校验并解析系统种子 JSON 结构。"""
    if not isinstance(raw, dict):
        raise SeedError("种子文件根节点必须是 JSON 对象")

    raw_admins = raw.get("admin_users", [])
    raw_mails = raw.get("mail_accounts", [])
    if not isinstance(raw_admins, list) or not isinstance(raw_mails, list):
        raise SeedError("admin_users 与 mail_accounts 必须为数组")

    admins: list[AdminUserSeed] = []
    for idx, item in enumerate(raw_admins):
        if not isinstance(item, dict):
            raise SeedError(f"admin_users[{idx}] 必须为对象")
        username = str(item.get("username", "")).strip()
        email = str(item.get("email", "")).strip().lower()
        password = str(item.get("password", "") or "")
        password_hash = str(item.get("password_hash", "") or "")
        status = str(item.get("status", "active")).strip() or "active"
        if len(username) < 2 or "@" not in email:
            raise SeedError(f"admin_users[{idx}] 缺少有效的 username 或 email")
        if not password and not password_hash:
            raise SeedError(f"admin_users[{idx}] ({username}) 必须提供 password 或 password_hash")
        if status not in ("active", "disabled"):
            raise SeedError(f"admin_users[{idx}] ({username}) status 仅支持 active / disabled")
        admins.append(
            AdminUserSeed(
                username=username,
                email=email,
                password=password,
                password_hash=password_hash,
                status=status,
            )
        )

    mails: list[MailAccountSeed] = []
    for idx, item in enumerate(raw_mails):
        if not isinstance(item, dict):
            raise SeedError(f"mail_accounts[{idx}] 必须为对象")
        name = str(item.get("name", "")).strip()
        smtp_host = str(item.get("smtp_host", "")).strip()
        smtp_port = int(item.get("smtp_port", 465))
        use_tls = bool(item.get("use_tls", True))
        username = str(item.get("username", "")).strip()
        password = str(item.get("password", "") or "")
        from_email = str(item.get("from_email", "")).strip().lower()
        from_name = str(item.get("from_name", "Universal Agent")).strip() or "Universal Agent"
        enabled = bool(item.get("enabled", True))
        priority = int(item.get("priority", 100))
        if not name or not smtp_host or not username or not password or "@" not in from_email:
            raise SeedError(f"mail_accounts[{idx}] 缺少必填字段（name/smtp_host/username/password/from_email）")
        if not (1 <= smtp_port <= 65535):
            raise SeedError(f"mail_accounts[{idx}] smtp_port 超出合法范围：{smtp_port}")
        mails.append(
            MailAccountSeed(
                name=name,
                smtp_host=smtp_host,
                smtp_port=smtp_port,
                use_tls=use_tls,
                username=username,
                password=password,
                from_email=from_email,
                from_name=from_name,
                enabled=enabled,
                priority=priority,
            )
        )

    return SystemSeedBundle(admin_users=admins, mail_accounts=mails)


def export_seed_from_connection(conn: Any, *, decrypt_fn: Any) -> dict[str, Any]:
    """从现有数据库读取发信邮箱池与管理员账号，解密 SMTP 授权码以便跨环境重新加密。"""
    with conn.cursor() as cur:
        cur.execute(
            """
            SELECT u.username, u.email, u.password_hash, u.status
            FROM identity.users AS u
            JOIN identity.user_roles AS ur ON ur.user_id = u.id
            WHERE ur.role_code = 'admin'
            ORDER BY u.id ASC
            """
        )
        admin_rows = cur.fetchall()

        cur.execute(
            """
            SELECT name, smtp_host, smtp_port, use_tls, username, password_ciphertext,
                   from_email, from_name, enabled, priority
            FROM system.mail_accounts
            ORDER BY priority ASC, created_at ASC
            """
        )
        mail_rows = cur.fetchall()

    admin_users = [
        {
            "username": row[0],
            "email": row[1],
            "password": "",
            "password_hash": row[2],
            "status": row[3],
        }
        for row in admin_rows
    ]

    mail_accounts = []
    for row in mail_rows:
        ciphertext = bytes(row[5]) if isinstance(row[5], memoryview) else row[5]
        plaintext = decrypt_fn(ciphertext)
        mail_accounts.append(
            {
                "name": row[0],
                "smtp_host": row[1],
                "smtp_port": int(row[2]),
                "use_tls": bool(row[3]),
                "username": row[4],
                "password": plaintext,
                "from_email": row[6],
                "from_name": row[7],
                "enabled": bool(row[8]),
                "priority": int(row[9]),
            }
        )

    return {
        "admin_users": admin_users,
        "mail_accounts": mail_accounts,
    }


def apply_seed_to_connection(
    conn: Any,
    bundle: SystemSeedBundle,
    *,
    encrypt_fn: Any,
    hash_password_fn: Any,
    dry_run: bool = False,
) -> dict[str, int]:
    """幂等写入系统发信邮箱池与初始管理员账号。"""
    stats = {
        "admin_inserted": 0,
        "admin_ensured": 0,
        "mail_inserted": 0,
        "mail_updated": 0,
    }

    with conn.cursor() as cur:
        for admin in bundle.admin_users:
            cur.execute(
                "SELECT id FROM identity.users WHERE username = %s OR email = %s LIMIT 1",
                (admin.username, admin.email),
            )
            existing = cur.fetchone()
            if existing is None:
                stats["admin_inserted"] += 1
                if not dry_run:
                    pw_hash = hash_password_fn(admin.password) if admin.password else admin.password_hash
                    cur.execute(
                        """
                        INSERT INTO identity.users (username, email, password_hash, status)
                        VALUES (%s, %s, %s, %s)
                        RETURNING id
                        """,
                        (admin.username, admin.email, pw_hash, admin.status),
                    )
                    user_id = cur.fetchone()[0]
                    cur.execute(
                        """
                        INSERT INTO identity.user_roles (user_id, role_code)
                        VALUES (%s, 'admin')
                        ON CONFLICT (user_id, role_code) DO NOTHING
                        """,
                        (user_id,),
                    )
            else:
                stats["admin_ensured"] += 1
                if not dry_run:
                    cur.execute(
                        """
                        INSERT INTO identity.user_roles (user_id, role_code)
                        VALUES (%s, 'admin')
                        ON CONFLICT (user_id, role_code) DO NOTHING
                        """,
                        (existing[0],),
                    )

        for mail in bundle.mail_accounts:
            ciphertext = encrypt_fn(mail.password)
            cur.execute(
                """
                SELECT id FROM system.mail_accounts
                WHERE smtp_host = %s AND username = %s AND from_email = %s
                LIMIT 1
                """,
                (mail.smtp_host, mail.username, mail.from_email),
            )
            existing_mail = cur.fetchone()
            if existing_mail is None:
                stats["mail_inserted"] += 1
                if not dry_run:
                    cur.execute(
                        """
                        INSERT INTO system.mail_accounts (
                            name, smtp_host, smtp_port, use_tls, username,
                            password_ciphertext, from_email, from_name, enabled, priority
                        )
                        VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s)
                        """,
                        (
                            mail.name,
                            mail.smtp_host,
                            mail.smtp_port,
                            mail.use_tls,
                            mail.username,
                            ciphertext,
                            mail.from_email,
                            mail.from_name,
                            mail.enabled,
                            mail.priority,
                        ),
                    )
            else:
                stats["mail_updated"] += 1
                if not dry_run:
                    cur.execute(
                        """
                        UPDATE system.mail_accounts
                        SET name = %s,
                            smtp_port = %s,
                            use_tls = %s,
                            password_ciphertext = %s,
                            from_name = %s,
                            enabled = %s,
                            priority = %s,
                            updated_at = now()
                        WHERE id = %s
                        """,
                        (
                            mail.name,
                            mail.smtp_port,
                            mail.use_tls,
                            ciphertext,
                            mail.from_name,
                            mail.enabled,
                            mail.priority,
                            existing_mail[0],
                        ),
                    )

    if not dry_run:
        conn.commit()
    return stats


def _connect(database_url: str) -> Any:
    try:
        import psycopg  # type: ignore[import-not-found]
    except ImportError as exc:
        raise SeedError("缺少 psycopg 依赖，请在 Conda 环境（learn-agent）中运行本脚本") from exc
    return psycopg.connect(database_url)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="系统基线私有种子导出与导入工具")
    parser.add_argument("--database-url", help="显式指定 PostgreSQL 连接串（默认读取 backend/.env）")
    parser.add_argument("--env-file", type=Path, default=DEFAULT_ENV_FILE, help="环境变量文件路径")
    parser.add_argument("--file", type=Path, default=DEFAULT_SEED_FILE, help="私有种子 JSON 文件路径")

    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("export", help="从当前数据库导出管理员与发信邮箱池至本地私有种子文件")
    apply_parser = sub.add_parser("apply", help="将私有种子文件按当前环境密钥重新加密并幂等写入数据库")
    apply_parser.add_argument("--dry-run", action="store_true", help="仅预览变更数量，不写入数据库")

    args = parser.parse_args(argv)
    db_url = resolve_database_url(args.database_url, args.env_file)

    from app.core.security import hash_password
    from app.modules.models.credentials import decrypt_key, encrypt_key

    if args.command == "export":
        with _connect(db_url) as conn:
            payload = export_seed_from_connection(conn, decrypt_fn=decrypt_key)
        args.file.parent.mkdir(parents=True, exist_ok=True)
        args.file.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        try:
            os.chmod(args.file, 0o600)
        except OSError:
            pass
        print(
            f"EXPORTED: {args.file} "
            f"(admin_users={len(payload['admin_users'])}, mail_accounts={len(payload['mail_accounts'])})"
        )
        return 0

    if not args.file.is_file():
        raise SeedError(f"未找到私有种子文件：{args.file}（可先执行 export 或复制 system_seed.example.json）")
    raw = json.loads(args.file.read_text(encoding="utf-8"))
    bundle = parse_seed_bundle(raw)

    with _connect(db_url) as conn:
        stats = apply_seed_to_connection(
            conn,
            bundle,
            encrypt_fn=encrypt_key,
            hash_password_fn=hash_password,
            dry_run=args.dry_run,
        )
    prefix = "[DRY-RUN] " if args.dry_run else ""
    print(
        f"{prefix}APPLIED: admin_inserted={stats['admin_inserted']} admin_ensured={stats['admin_ensured']} "
        f"mail_inserted={stats['mail_inserted']} mail_updated={stats['mail_updated']}"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except SeedError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        raise SystemExit(1) from exc
