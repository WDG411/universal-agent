-- Allow speech models in new and existing model catalogs.
BEGIN;
ALTER TABLE model_catalog.models
    DROP CONSTRAINT IF EXISTS models_kind_check,
    ADD CONSTRAINT models_kind_check CHECK (kind IN ('chat', 'embedding', 'rerank', 'asr', 'tts'));
COMMIT;
