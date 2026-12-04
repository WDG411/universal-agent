-- 用户级知识库解析配置：按账号密文保存个人 MinerU Token，实现多租户隔离。
CREATE TABLE IF NOT EXISTS knowledge.user_settings (
    user_id bigint PRIMARY KEY REFERENCES identity.users (id) ON DELETE CASCADE,
    mineru_token_ciphertext bytea,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
