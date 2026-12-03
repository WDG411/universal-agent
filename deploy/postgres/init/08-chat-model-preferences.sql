BEGIN;

CREATE TABLE IF NOT EXISTS model_catalog.chat_model_preferences (
    user_id bigint NOT NULL REFERENCES identity.users (id) ON DELETE CASCADE,
    role text NOT NULL,
    model_id text NOT NULL,
    PRIMARY KEY (user_id, role),
    FOREIGN KEY (user_id, model_id) REFERENCES model_catalog.models (user_id, id) ON DELETE CASCADE
);

COMMIT;
