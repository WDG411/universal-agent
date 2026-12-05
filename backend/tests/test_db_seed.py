"""验证系统基线种子工具（scripts/db_seed.py）的解析校验、解密导出、跨环境重加密与幂等写入。"""

from __future__ import annotations

import importlib.util
from pathlib import Path
import sys
from unittest.mock import MagicMock

import pytest

_SCRIPT_PATH = Path(__file__).resolve().parents[2] / "scripts" / "db_seed.py"
_SPEC = importlib.util.spec_from_file_location("db_seed_module", _SCRIPT_PATH)
assert _SPEC is not None and _SPEC.loader is not None
db_seed = importlib.util.module_from_spec(_SPEC)
sys.modules["db_seed_module"] = db_seed
_SPEC.loader.exec_module(db_seed)


def test_parse_seed_bundle_validates_required_fields():
    bundle = db_seed.parse_seed_bundle(
        {
            "admin_users": [
                {"username": "admin", "email": "Admin@Example.com", "password": "secret123"},
            ],
            "mail_accounts": [
                {
                    "name": "QQ 邮箱",
                    "smtp_host": "smtp.qq.com",
                    "smtp_port": 465,
                    "use_tls": True,
                    "username": "10001@qq.com",
                    "password": "auth-code",
                    "from_email": "10001@QQ.com",
                }
            ],
        }
    )
    assert len(bundle.admin_users) == 1
    assert bundle.admin_users[0].email == "admin@example.com"
    assert len(bundle.mail_accounts) == 1
    assert bundle.mail_accounts[0].from_email == "10001@qq.com"

    with pytest.raises(db_seed.SeedError):
        db_seed.parse_seed_bundle({"admin_users": [{"username": "a", "email": "bad"}], "mail_accounts": []})


def test_export_and_apply_roundtrip_reencrypts_and_is_idempotent():
    # 1. 模拟导出（旧密钥解密）
    export_cur = MagicMock()
    export_cur.fetchall.side_effect = [
        [("admin", "admin@example.com", "$argon2id$hash", "active")],
        [
            (
                "QQ 主邮箱",
                "smtp.qq.com",
                465,
                True,
                "2237@qq.com",
                b"OLD_ENC:my-secret-code",
                "2237@qq.com",
                "Universal Agent",
                True,
                100,
            )
        ],
    ]
    export_conn = MagicMock()
    export_conn.cursor.return_value.__enter__.return_value = export_cur

    exported = db_seed.export_seed_from_connection(
        export_conn,
        decrypt_fn=lambda b: b.decode("utf-8").removeprefix("OLD_ENC:"),
    )
    assert exported["admin_users"][0]["username"] == "admin"
    assert exported["mail_accounts"][0]["password"] == "my-secret-code"

    # 2. 模拟首次导入（新密钥重新加密，插入新管理员与新邮箱）
    bundle = db_seed.parse_seed_bundle(exported)
    apply_cur = MagicMock()
    apply_cur.fetchone.side_effect = [
        None,       # admin not exists
        (1,),       # RETURNING id
        None,       # mail not exists
    ]
    apply_conn = MagicMock()
    apply_conn.cursor.return_value.__enter__.return_value = apply_cur

    stats = db_seed.apply_seed_to_connection(
        apply_conn,
        bundle,
        encrypt_fn=lambda s: f"NEW_ENC:{s}".encode("utf-8"),
        hash_password_fn=lambda s: f"HASH:{s}",
    )
    assert stats == {"admin_inserted": 1, "admin_ensured": 0, "mail_inserted": 1, "mail_updated": 0}
    apply_conn.commit.assert_called_once()

    # 验证写入的密文已切换为新密钥加密结果
    mail_insert_call = [c for c in apply_cur.execute.call_args_list if "INSERT INTO system.mail_accounts" in c.args[0]][0]
    assert b"NEW_ENC:my-secret-code" in mail_insert_call.args[1]

    # 3. 模拟重复导入（幂等更新已有邮箱与确保管理员角色）
    apply_cur2 = MagicMock()
    apply_cur2.fetchone.side_effect = [
        (1,),            # admin already exists
        ("mail-uuid",),  # mail already exists
    ]
    apply_conn2 = MagicMock()
    apply_conn2.cursor.return_value.__enter__.return_value = apply_cur2

    stats2 = db_seed.apply_seed_to_connection(
        apply_conn2,
        bundle,
        encrypt_fn=lambda s: f"NEW_ENC:{s}".encode("utf-8"),
        hash_password_fn=lambda s: f"HASH:{s}",
    )
    assert stats2 == {"admin_inserted": 0, "admin_ensured": 1, "mail_inserted": 0, "mail_updated": 1}
