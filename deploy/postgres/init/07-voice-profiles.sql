BEGIN;

CREATE TABLE IF NOT EXISTS identity.voice_profiles (
    id uuid PRIMARY KEY,
    user_id bigint NOT NULL REFERENCES identity.users (id) ON DELETE CASCADE,
    model_id text NOT NULL,
    name varchar(80) NOT NULL CHECK (length(btrim(name)) > 0),
    upstream_voice_id text NOT NULL CHECK (length(upstream_voice_id) > 0),
    status varchar(16) NOT NULL CHECK (status IN ('pending', 'ready', 'failed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (user_id, model_id) REFERENCES model_catalog.models (user_id, id) DEFERRABLE INITIALLY DEFERRED
);

CREATE INDEX IF NOT EXISTS ix_voice_profiles_owner ON identity.voice_profiles (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS ix_voice_profiles_model ON identity.voice_profiles (model_id);

COMMIT;
