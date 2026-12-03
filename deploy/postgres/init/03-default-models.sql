BEGIN;

-- Provision private copies at registration. Templates contain no credentials.
CREATE FUNCTION model_catalog.initialize_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO model_catalog.revision (user_id) VALUES (NEW.id);
    INSERT INTO model_catalog.platforms (user_id, name, provider)
    VALUES (NEW.id, 'Ollama', 'ollama'), (NEW.id, 'DashScope', 'dashscope');

    INSERT INTO model_catalog.models (user_id, upstream_name, display_name, platform_id, kind, dimensions)
    SELECT NEW.id, seed.name, seed.label, platform.id, seed.kind, seed.dimensions
    FROM (VALUES
        ('qwen3.5:4b', 'Qwen 3.5 4B', 'ollama', 'chat', NULL),
        ('qwen3-embedding:0.6b', 'Qwen 3 Embedding 0.6B', 'ollama', 'embedding', 1024),
        ('kimi-k3.1-pro', 'Kimi K3.1 Pro', 'dashscope', 'chat', NULL),
        ('qwen3.7-plus', 'Qwen 3.7 Plus', 'dashscope', 'chat', NULL),
        ('text-embedding-v4', 'Text Embedding v4', 'dashscope', 'embedding', 1024),
        ('gte-rerank-v2', 'GTE Rerank v2', 'dashscope', 'rerank', NULL)
    ) AS seed(name, label, provider, kind, dimensions)
    JOIN model_catalog.platforms AS platform ON platform.user_id = NEW.id AND platform.provider = seed.provider;

    INSERT INTO model_catalog.role_bindings (user_id, role, kind, model_id)
    SELECT NEW.id, seed.role, model.kind, model.id
    FROM (VALUES
        ('router', 'qwen3.5:4b'), ('chitchat', 'qwen3.5:4b'),
        ('normal', 'qwen3.5:4b'), ('reviewer', 'qwen3.5:4b'),
        ('query_expansion', 'qwen3.5:4b'), ('chunking_advisor', 'qwen3.5:4b'),
        ('embedding', 'qwen3-embedding:0.6b')
    ) AS seed(role, name)
    JOIN model_catalog.models AS model ON model.user_id = NEW.id AND model.upstream_name = seed.name;

    PERFORM pg_notify('model_catalog_changed', NEW.id::text);
    RETURN NEW;
END;
$$;

CREATE TRIGGER initialize_model_catalog
AFTER INSERT ON identity.users
FOR EACH ROW EXECUTE FUNCTION model_catalog.initialize_account();

COMMIT;
