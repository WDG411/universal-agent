from datetime import datetime, timezone
from pathlib import Path
from unittest.mock import AsyncMock, Mock, patch

import pytest

from app.core.config import settings
from app.modules.knowledge.exceptions import MinerUTokenMissingError
from app.modules.knowledge.ingestion.parsers import parse_document_to_markdown, validate_upload_supported
from app.modules.knowledge.models import KnowledgeUserSettings
from app.modules.knowledge.schemas import UpdateKnowledgeSettingsRequest
from app.modules.knowledge.service import KnowledgeService
from app.modules.models.credentials import encrypt_key


@pytest.fixture(autouse=True)
def _secret(monkeypatch):
    monkeypatch.setattr(settings.model_credentials, "secret", "test-independent-encryption-secret")
    monkeypatch.setattr(settings.rag, "mineru_token", "")


@pytest.mark.asyncio
async def test_knowledge_settings_encrypts_echoes_and_clears_user_mineru_token():
    stored: dict[int, KnowledgeUserSettings] = {}
    session = Mock()
    svc = KnowledgeService(session)

    async def fake_get(user_id: int):
        return stored.get(user_id)

    async def fake_save(user_id: int, ciphertext: bytes | None):
        now = datetime.now(timezone.utc)
        rec = KnowledgeUserSettings(
            user_id=user_id,
            mineru_token_ciphertext=ciphertext,
            created_at=now,
            updated_at=now,
        )
        stored[user_id] = rec
        return rec

    svc.repo.get_user_settings = AsyncMock(side_effect=fake_get)
    svc.repo.save_mineru_token = AsyncMock(side_effect=fake_save)

    # 初始未配置
    initial = await svc.get_settings(10)
    assert initial.has_mineru_token is False
    assert initial.mineru_token is None
    assert initial.uses_server_fallback is False

    # 保存个人 Token 后应以密文存库，并对本人回显明文
    saved = await svc.update_settings(10, UpdateKnowledgeSettingsRequest(mineru_token="  mineru-user-token-xyz  "))
    assert saved.has_mineru_token is True
    assert saved.mineru_token == "mineru-user-token-xyz"
    assert stored[10].mineru_token_ciphertext is not None
    assert b"mineru-user-token-xyz" not in stored[10].mineru_token_ciphertext
    assert await svc.resolve_mineru_token(10) == "mineru-user-token-xyz"

    # 清空后恢复未配置状态
    cleared = await svc.update_settings(10, UpdateKnowledgeSettingsRequest(mineru_token="   "))
    assert cleared.has_mineru_token is False
    assert cleared.mineru_token is None
    assert await svc.resolve_mineru_token(10) == ""


def test_validate_upload_supported_respects_user_mineru_token():
    with pytest.raises(MinerUTokenMissingError):
        validate_upload_supported("paper.pdf", require_parser=True, mineru_token="")

    assert validate_upload_supported("paper.pdf", require_parser=True, mineru_token="user-personal-token") == "PDF"
    assert validate_upload_supported("notes.md", require_parser=True, mineru_token="") == "MD"


@pytest.mark.asyncio
async def test_parse_document_to_markdown_uses_explicit_user_token(tmp_path: Path):
    sample = tmp_path / "demo.pdf"
    sample.write_bytes(b"%PDF-1.4\n%%EOF")

    with patch(
        "app.modules.knowledge.ingestion.parsers._extract_with_mineru_sync",
        return_value="# Parsed Heading\n\nBody",
    ) as mock_extract:
        text = await parse_document_to_markdown(sample, mineru_token="user-own-mineru-token")

    assert text == "# Parsed Heading\n\nBody"
    mock_extract.assert_called_once_with(sample, "user-own-mineru-token", None)
