from collections.abc import Callable

import pytest
from fastapi.testclient import TestClient


@pytest.fixture
def configure_ollama_catalog() -> Callable:
    """Create model bindings explicitly for tests that exercise real API entry points."""
    def configure(
        client: TestClient,
        headers: dict[str, str],
        *,
        chat: bool = True,
        embedding: bool = True,
    ) -> dict[str, str]:
        client.post("/api/models/platforms/create", headers=headers, json={
            "name": "Test Ollama", "provider": "ollama",
        }).raise_for_status()
        platform = client.get("/api/models/list", headers=headers).json()["platforms"][0]
        specs = (
            ("chat", "qwen3.5:4b", None, chat,
             ("router", "chitchat", "normal", "reviewer", "query_expansion", "chunking_advisor")),
            ("embedding", "qwen3-embedding:0.6b", 1024, embedding, ("embedding",)),
        )
        for kind, upstream, dimensions, enabled, _ in specs:
            if enabled:
                client.post("/api/models/create", headers=headers, json={
                    "platform_id": platform["id"], "display_name": upstream,
                    "upstream_name": upstream, "kind": kind, "dimensions": dimensions,
                }).raise_for_status()
        models = client.get("/api/models/list", headers=headers).json()["models"]
        ids = {row["kind"]: row["id"] for row in models}
        for kind, _, _, enabled, roles in specs:
            if enabled:
                for role in roles:
                    client.post("/api/models/set-role", headers=headers, json={
                        "role": role, "model_id": ids[kind],
                    }).raise_for_status()
        return ids

    return configure


@pytest.fixture
def insert_embedding_model():
    def insert(db, user_id: int) -> str:
        platform_id = db.execute(
            "INSERT INTO model_catalog.platforms (user_id, name, provider) VALUES (%s, 'Fixture', 'ollama') RETURNING id",
            (user_id,),
        ).fetchone()[0]
        return db.execute(
            """INSERT INTO model_catalog.models (user_id, platform_id, display_name, upstream_name, kind, dimensions)
               VALUES (%s, %s, 'Fixture', 'fixture-embedding', 'embedding', 1024) RETURNING id""",
            (user_id, platform_id),
        ).fetchone()[0]

    return insert
