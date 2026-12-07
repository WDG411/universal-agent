-- 005: 解除知识库建库与上传对单一向量模型的强绑定，向量模型按文档独立记录于 knowledge.ingestion_jobs.embedding_model。

ALTER TABLE knowledge.bases DROP CONSTRAINT IF EXISTS bases_embedding_model_check;
ALTER TABLE knowledge.bases ALTER COLUMN embedding_model SET DEFAULT '';
