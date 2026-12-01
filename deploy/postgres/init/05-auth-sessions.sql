-- 持久登录会话和刷新令牌轮换记录。
BEGIN;  -- 原子安装会话表和轮换表。
CREATE TABLE IF NOT EXISTS identity.sessions (  -- 登录会话是 JWT 撤销的事实来源。
    id uuid PRIMARY KEY,  -- Access Token 的 sid。
    user_id bigint NOT NULL REFERENCES identity.users (id) ON DELETE CASCADE,  -- 将会话归属唯一账户。
    created_at timestamptz NOT NULL DEFAULT now(),  -- 首次签发时间。
    expires_at timestamptz NOT NULL,  -- 会话家族最长有效期。
    revoked_at timestamptz  -- 主动退出或检测到重放时记录撤销。
);  -- 结束登录会话定义。
CREATE INDEX IF NOT EXISTS ix_sessions_owner ON identity.sessions (user_id);  -- 支持账户级撤销。
CREATE TABLE IF NOT EXISTS identity.refresh_tokens (  -- 保持令牌轮换关系以识别重放。
    token_hash bytea PRIMARY KEY,  -- 保存随机值的摘要。
    session_id uuid NOT NULL REFERENCES identity.sessions (id) ON DELETE CASCADE,  -- 相同家族使用同一个 sid。
    issued_at timestamptz NOT NULL DEFAULT now(),  -- 记录每次轮换发放时间。
    used_at timestamptz  -- 非空表示此令牌已使用过一次。
);  -- 结束刷新令牌定义。
CREATE INDEX IF NOT EXISTS ix_refresh_tokens_session ON identity.refresh_tokens (session_id);  -- 支持清理过期会话。
COMMIT;  -- 保存所有身份表变更。
