# 模块设计文档 05：知识库与混合 RAG 模块（Knowledge & Hybrid RAG）

- **文档版本**：2026-12-13
- **适用范围**：`crates/ai-runtime`、`crates/gateway-server`、`frontend/src/features/knowledge`、Android 知识库客户端
- **核对基线**：历史提交 `f5a4fd9`、数据库迁移 `deploy/migrations/001_schema.sql`、当前 Rust/React 实现

---

## 1. 模块定位与边界

### 1.1 核心职责

知识库与混合 RAG 模块负责**文字聊天场景**下的非结构化文档全生命周期治理与高精度证据召回：

1. **多租户知识库与个人解析凭据管理**：按 `user_id` 隔离知识库（`knowledge.bases`）、文档（`knowledge.documents`）与用户私有 MinerU 解析令牌（`knowledge.user_settings`，SEC-02 混合信封加密传输，服务端不提供公共解析凭据）。
2. **对象存储与断点续传式异步入库**：原始文档直存 MinIO，基于 PostgreSQL `knowledge.ingestion_jobs` 持久化作业表 + 会话级顾问锁（`pg_try_advisory_lock`） + 租约心跳续期 + RabbitMQ `q.knowledge.ingest` 唤醒，完成文档解析、断点保存、可选 LLM 结构修复（`document_repair`）、父子切块（`ParentChildChunker`）、上下文前缀增强（`<=50` 字 Contextual Retrieval）及 Milvus 向量写入。
3. **文本对话专属混合检索（Hybrid RAG）**：基于 Milvus 原生稠密向量（COSINE）+ 稀疏向量（中文 BM25 / BGE-M3 IP）双路召回、RRF 融合（`k=60`）、跨编码器精排（`Reranker`）与父块回表（`knowledge.parent_chunks`），输出带精确页码与段落锚点（`SourceAnchor`）的可溯源证据。
4. **多代际安全清理与级联删除**：当用户删除文档/知识库或切换 Embedding 模型代际（`model_catalog.models.catalog_id`）时，通过 Transactional Outbox（`infra.outbox_events`）投递 `q.resource.cleanup`，幂等清理 Milvus 多代际集合向量与 MinIO 原始文件及解析断点，杜绝幽灵向量与孤儿对象。

### 1.2 明确不做什么（边界红线）

- **严禁进入实时语音链路**：`HybridRagPipeline::retrieve` 与 `MilvusHttpHybridStore::hybrid_search` 均显式接收 `ChatChannel`，遇到 `ChatChannel::Voice` 必须立即返回 `Err(RagError::VoiceChannelForbidden)`；实时语音通话不得触发知识库检索或挂载任何 RAG 工具。
- **不负责长期用户记忆（Long-Term Memory）**：跨会话个人事实提炼与 `<30ms` 记忆召回由 `memory` Schema 与 `q.memory.extract` 独立负责，不混入知识库 `knowledge.*` 表与知识库 Milvus Collection。
- **不将原始文件持久化在本地业务磁盘**：上传与解析临时文件仅允许存在于请求/任务级 `TemporaryDirectory`，所有原始文档与解析检查点（`_checkpoints/{doc_id}/`）一律持久化到 MinIO。
- **不提供服务端公共 MinerU Token**：PDF/复杂版面云解析仅读取当前用户在 `knowledge.user_settings.mineru_token_ciphertext` 中保存的个人加密凭据。

### 1.3 对外提供的 Rust Trait / Service 接口与跨模块依赖

#### 已在 `crates/ai-runtime/src/{rag,workers,prod_adapters}.rs` 定义的核心接口

| 类型 / Trait | 所在文件 | 职责说明 |
| :--- | :--- | :--- |
| `MinerUParser` | `crates/ai-runtime/src/rag.rs` | 文档解析适配抽象：`parse_document(doc_id, raw_bytes, mime_type) -> Result<ParsedDocument, RagError>` |
| `ContextSummaryGenerator` / `DefaultContextSummarizer` | `crates/ai-runtime/src/rag.rs` | 为子块生成 `<=50` Unicode 字符上下文前缀（`CONTEXT_PREFIX_MAX_CHARS = 50`） |
| `ParentChildChunker` | `crates/ai-runtime/src/rag.rs` | 父子分块器，保留 `SourceAnchor`（`doc_id`, `doc_title`, `page_number`, `paragraph_start`, `paragraph_end`, `section_heading`） |
| `HybridEmbedder` | `crates/ai-runtime/src/rag.rs` | 双路向量化抽象：`embed_dense(&str) -> Vec<f32>`、`embed_sparse(&str) -> SparseVector` |
| `MilvusHybridStore` / `MilvusHttpHybridStore` | `crates/ai-runtime/src/{rag,prod_adapters}.rs` | Milvus v2 REST 混合存储与检索：`upsert_chunks`、`search_dense`、`search_sparse`、`get_parents`、`hybrid_search` |
| `Reranker` | `crates/ai-runtime/src/rag.rs` | 跨编码器重排抽象：`rerank(query, candidates, top_n) -> Result<Vec<RerankedScore>, RagError>` |
| `HybridRagPipeline` | `crates/ai-runtime/src/rag.rs` | 端到端入库与检索编排：`ingest_document(...)`、`retrieve(channel, kb_id, query)` |
| `KnowledgeIngestWorker` / `IdempotencyStore` / `DocumentBlobReader` | `crates/ai-runtime/src/workers.rs` | `q.knowledge.ingest` 幂等消费者抽象 |

#### 待在 `crates/gateway-server` 补齐的控制面 Service 接口

- `KnowledgeService`：知识库 CRUD、配置更新、个人解析设置（SEC-02 加密读/写）、混合检索预览。
- `KnowledgeDocumentService`：Multipart 流式上传至 MinIO、分块策略建议（调用 `chunking_advisor` 角色）、确认入库（写 `knowledge.ingestion_jobs` + Outbox）、失败重试、启停、级联删除（写 Outbox `q.resource.cleanup`）。
- `KnowledgePgRepository`：封装 `knowledge.{user_settings,bases,documents,ingestion_jobs,parent_chunks}` 的事务读写与 `FOR UPDATE SKIP LOCKED` 租约领取。

#### 跨模块依赖

| 依赖模块 | 依赖方式与契约 |
| :--- | :--- |
| `identity`（Auth & SEC-02） | 鉴权 `AuthPrincipal.user_id`；`X-Client-Pubkey` 混合信封加密回显 `mineru_token`；服务端主密钥加密落库 `mineru_token_ciphertext` |
| `model_catalog` | 读取用户绑定的 `embedding`、`rerank`、`query_expansion`、`document_repair`、`chunking_advisor` 模型配置与 `catalog_id` 代际快照 |
| `infra`（Outbox + RabbitMQ） | 写入 `infra.outbox_events` 路由 `knowledge.ingest.requested` 与 `resource.cleanup.requested`；通过 `infra.consumed_events` 保障消费幂等 |
| `streams`（Redis Streams） | 发布用户级知识库入库状态变更事件（替代历史 PG LISTEN/NOTIFY 内存扇出），供前端 `/api/knowledge/events` SSE 实时刷新 |
| `conversation`（文字对话 Agent） | 仅在 `ChatChannel::Text` 路径下通过 `HybridRagPipeline::retrieve` 注入带 `[doc_title p.X ¶Y-Z]` 锚点的参考上下文 |

---

## 2. 历史实现继承与现状缺口对照

逐项对照历史提交 `f5a4fd9`（Python/FastAPI + React）、`deploy/migrations/001_schema.sql` 与当前 Rust/React 实现：

| 能力域 | 历史实现 (`f5a4fd9`) | 当前现状 (Rust / React) | 缺口等级与待补齐细节 |
| :--- | :--- | :--- | :--- |
| **用户个人解析设置 (`knowledge.user_settings`)** | `router.py` 提供 `GET/POST /api/knowledge/settings`，结合 `CLIENT_PUBKEY_HEADER` 做 SEC-02 信封加密回显，`worker.py` 解密 `mineru_token_ciphertext` | `001_schema.sql` 已建表；`gateway-server/src/http.rs` **未实现路由**，无 PG 存储读写 | **P0 缺口**：补齐 `GET/POST /api/knowledge/settings`、SEC-02 `wrap_optional_secret` 回显及主密钥加密落库 |
| **知识库与文档 CRUD** | `router.py` + `service.py` + `document_service.py` 完整实现建/改/配/删库及文档启停、删文档 | `http.rs` 仅存空桩：`GET /api/knowledge/bases` 返回 `[]`，`GET /api/knowledge/list` 返回 `{"items":[]}`，`GET/DELETE .../documents` 为假响应，**无创建/更新/配置/上传/入库路由** | **P0 缺口**：以 PostgreSQL 替换所有空桩，补齐完整生命周期路由与权限校验（`user_id` 强制隔离） |
| **MinIO 文档上传与下载** | `object_storage.py` 实现 `minio://{bucket}/{user_id}/{kb_id}/{doc_id}{suffix}` 流式上传（`put_stream`/`put_file`）、体积限制检查、落库失败补偿删除、`open_local_copy` 临时拉取 | `gateway-server/src/mq.rs` 仅有 `MinioClient::delete_objects` / `health_check`；`ai-runtime/src/prod_adapters.rs` 仅有 `MinioHttpPromptStore`（声纹专用且仅用 Basic Auth，缺少 AWS SigV4）；**缺少 multipart 解析与文档上传/下载** | **P0 缺口**：实现 HTTP `multipart/form-data` 流式解析、AWS SigV4 签名 MinIO 客户端、`put_object`/`get_object`/`delete_prefix` 及体积上限（默认 50MB）与失败补偿删除 |
| **解析断点持久化（零本地落盘）** | `parse_checkpoint.py` 将 `pages.txt`、`{start:010d}-{end:010d}.md`、`raw.md`、`parsed.md` 存入 MinIO `_checkpoints/{doc_id}/`，支持协作停机（`ParsePaused`）与页级恢复 | 当前 Rust **未实现** `ParseCheckpoint` 与 MinerU HTTP 生产适配器（仅定义 `MinerUParser` trait） | **P1 缺口**：实现 `MinerUHttpParser` 与 `MinioParseCheckpoint`，支持分批解析断点续传与实时进度上报 |
| **异步入库任务租约与幂等重试 (`knowledge.ingestion_jobs`)** | `queue.py` + `worker.py` 实现 `FOR UPDATE SKIP LOCKED` 领取 + `pg_try_advisory_lock(hashtextextended(doc_id, 79810241))` 会话锁 + 60s 租约/15s 心跳续期 + `catalog_id` 代际校验 + `reuse_parent_chunks` 重建 | `001_schema.sql` 完整保留 `ingestion_jobs`（含 `lease_token`, `lease_until`, `catalog_id`, `reuse_parent_chunks` 及部分唯一索引）；`workers.rs` 仅有内存 trait 骨架 `KnowledgeIngestWorker`，未接入 PG 租约与 RabbitMQ 真实消费 | **P0 缺口**：接入 `knowledge.ingestion_jobs` 租约状态机、`catalog_id` 代际比对与 `q.knowledge.ingest` 消费者 |
| **文档修复器与分块策略建议** | `repairer.py` 按 `<=5000` 字切段（保代码围栏）调用 `document_repair`（回退 `router`），带保留率 `[0.45, 1.85]` 安全护栏；`chunking.py` 调用 `chunking_advisor` 返回结构化分块建议 | 当前 Rust **未实现** `DocumentRepairer` 与 `recommend_chunking` | **P1 缺口**：在 `ai-runtime` 补齐分段安全修复器与 `POST /api/knowledge/document-recommend-chunking` |
| **父子分块 (`knowledge.parent_chunks`) 与上下文前缀 (`<=50` 字)** | `splitter.py` 支持 `parent_child_markdown` / `recursive_character`，父块落 PG `knowledge.parent_chunks`（带 `section_path`），子块写 Milvus | `ai-runtime/src/rag.rs` 已实现 `ParentChildChunker` 与 `DefaultContextSummarizer`（强制 `<=50` 字 `CONTEXT_PREFIX_MAX_CHARS`），但 **`MilvusHttpHybridStore` 将父块误写入独立 Milvus Collection（`kb_{id}_parents`）而非 PG `knowledge.parent_chunks`**，且缺少 `section_path` 数组映射 | **P0 缺口**：父块统一落盘 PG `knowledge.parent_chunks` 并补充锚点字段；Milvus 仅存子块向量与元数据；补齐 LLM 上下文摘要实现 |
| **Milvus 稠密+稀疏混合检索与 RRF 融合** | `milvus.py` 按 `(base, model_name, catalog_id)` 分集合，内建中文 `BM25BuiltInFunction`，标量强制 `user_id == X and kb_id in [...]`，多库配置确定性合并、多查询改写（`multi_query`）、候选不足自动扩窗（最大 120） | `rag.rs` + `prod_adapters.rs` 已实现 `reciprocal_rank_fusion(k=60)` 与 `/v2/vectordb/entities/hybrid_search`，但**缺少 `user_id` 强制标量过滤**、缺少按模型代际分 Collection、缺少真实 Embedding/Reranker HTTP 适配器，且 `http.rs` 搜索路由为假实现 | **P0 缺口**：强制注入 `user_id` 标量过滤表达式；补齐 `OpenAiEmbeddingClient`/`BgeM3SparseClient`/`RerankerHttpClient`；打通多库检索与 `POST /api/knowledge/retrieve` |
| **精确锚点引用 (`SourceAnchor`)** | 历史仅记录 `section_path: list[str]` 与 `file_name`，无精确页码与段落起止范围 | `rag.rs` 已新增 `SourceAnchor`（`page_number`, `paragraph_start`, `paragraph_end`, `section_heading`）与 `format_citation()`（`[标题 p.3 ¶1-2]`），但 PG `parent_chunks` 表尚未包含页码/段落列（仅 `section_path`） | **P1 缺口**：在 `parent_chunks` 或扩展元数据中持久化页码与段落锚点，统一前后端引用结构 |
| **级联删除与孤儿清理** | `vector_cleanup.py` 解析新旧全部 `(model, catalog_id)` 集合，通过 Outbox `resource.cleanup.requested` 异步清理 Milvus + MinIO 原文件与 `_checkpoints/{doc_id}/` | `gateway-server/src/mq.rs` 已实现 `OutboxRelay` 与 `ResourceCleanupConsumer`（仅支持按 ID 删除，**缺按标量表达式 `doc_id == "..."` 删除与 MinIO 按前缀删断点**） | **P1 缺口**：扩展 `MilvusClient::delete_by_filter` 与 `MinioClient::delete_prefix`，打通删除文档/知识库时的 Outbox 事务写入 |
| **前端工作区 (`frontend/src/features/knowledge/`)** | `f5a4fd9` 具备完整侧边栏、新建/编辑/删除知识库、文档上传弹窗、分块策略推荐与确认入库、入库进度 SSE 实时刷新、检索参数设置与个人 MinerU Token 设置页 | 当前 `KnowledgeWorkspace.tsx` 仅支持列表展示、删除按钮与基础检索框；**缺失创建/编辑/删库、上传文件、分块配置与推荐、入库进度 SSE、MinerU Token 设置**；且 `DocumentStatus` 缺少 `uploaded`/`processing` 状态映射 | **P0 缺口**：对齐历史完整工作区能力与统一 API 契约，接入 `/api/knowledge/events` SSE |

---

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 表结构（基线 `deploy/migrations/001_schema.sql`）

全库采用**逻辑外键**（不声明物理 `FOREIGN KEY`），关联一致性与级联清理由应用层事务 + `infra.outbox_events` 显式维护。

1. **`knowledge.user_settings`**（用户个人解析凭据）
   - `user_id bigint PRIMARY KEY`（逻辑外键 `identity.users.id`）
   - `mineru_token_ciphertext bytea`（AES-256-GCM 密文，置 `NULL` 表示清除）
   - `created_at timestamptz NOT NULL DEFAULT now()`、`updated_at timestamptz NOT NULL DEFAULT now()`
2. **`knowledge.bases`**（知识库主表）
   - `id uuid PRIMARY KEY DEFAULT gen_random_uuid()`
   - `user_id bigint NOT NULL`
   - `name varchar(120) NOT NULL`（非空约束）
   - `description varchar(500) NOT NULL DEFAULT ''`
   - `embedding_model text NOT NULL DEFAULT ''`（可选默认向量模型偏好）
   - `config jsonb NOT NULL DEFAULT '{}'::jsonb`（存 `chunk_strategy`, `child_chunk_size`, `child_chunk_overlap`, `hybrid_bm25`, `rerank_enabled`, `rerank_model`, `top_k`, `query_strategy`）
   - `rerank_model text GENERATED ALWAYS AS (NULLIF(config->>'rerank_model', '')) STORED`
   - 索引：`ix_bases_owner_activity (user_id, updated_at DESC)`
3. **`knowledge.documents`**（文档元数据与就绪态统计）
   - `id uuid PRIMARY KEY DEFAULT gen_random_uuid()`
   - `kb_id uuid NOT NULL`、`user_id bigint NOT NULL`
   - `file_name varchar(255) NOT NULL`、`file_type varchar(30) NOT NULL`、`size_bytes bigint NOT NULL CHECK (> 0)`
   - `storage_path text NOT NULL UNIQUE`（强制 `minio://{bucket}/{user_id}/{kb_id}/{doc_id}{ext}`）
   - `enabled boolean NOT NULL DEFAULT true`
   - `status varchar(30) NOT NULL DEFAULT 'uploaded' CHECK (status IN ('uploaded', 'processing', 'ready', 'failed'))`
   - `parent_chunks integer NOT NULL DEFAULT 0`、`child_chunks integer NOT NULL DEFAULT 0`
   - 约束 `ck_documents_chunks_ready`：`status = 'ready'` 时双分块数必须 `> 0`，非 `ready` 时必须均为 `0`。
   - 索引：`ix_documents_base_time (kb_id, created_at DESC)`、`ix_documents_owner_time (user_id, created_at DESC)`、部分索引 `ix_documents_owner_kb_ready (user_id, kb_id) WHERE status = 'ready' AND enabled = true`
4. **`knowledge.ingestion_jobs`**（异步入库作业与租约表）
   - `id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY`
   - `doc_id uuid NOT NULL`、`user_id bigint NOT NULL`
   - `status varchar(16) NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'parsing', 'indexing', 'succeeded', 'failed'))`
   - `chunking jsonb NOT NULL DEFAULT '{}'::jsonb`、`reuse_parent_chunks boolean NOT NULL DEFAULT false`
   - `embedding_model text NOT NULL`、`catalog_id uuid`（模型代际快照）
   - `lease_token uuid`、`lease_until timestamptz`（约束 `ck_ingestion_jobs_lease_pair` 与 `ck_ingestion_jobs_lease_active_only`）
   - `error_message varchar(1000)`、`queued_at`、`started_at`、`finished_at`
   - 索引：`ix_ingestion_jobs_doc_history (doc_id, id DESC)`、部分唯一索引 `ux_ingestion_jobs_active_doc (doc_id) WHERE status IN ('queued', 'parsing', 'indexing')`（保证同一文档最多 1 个活跃任务）
5. **`knowledge.parent_chunks`**（父块正文与结构锚点）
   - `id uuid PRIMARY KEY DEFAULT gen_random_uuid()`
   - `doc_id uuid NOT NULL`、`chunk_index integer NOT NULL DEFAULT 0 CHECK (>= 0)`
   - `section_path text[] NOT NULL DEFAULT '{}'`
   - `content text NOT NULL`、`created_at timestamptz NOT NULL DEFAULT now()`
   - 唯一索引：`ux_parent_chunks_doc_index (doc_id, chunk_index)`
   - *后续增量迁移建议（002_knowledge_anchors.sql）*：补充 `page_number integer NOT NULL DEFAULT 1`、`paragraph_start integer NOT NULL DEFAULT 1`、`paragraph_end integer NOT NULL DEFAULT 1`，与 `ai-runtime::rag::SourceAnchor` 一一对齐。

### 3.2 MinIO Bucket 与对象路径规范

默认业务桶：`knowledge-documents`（可通过 `MINIO_KNOWLEDGE_BUCKET` 覆盖）。

| 资产类型 | URI / Object Key 规范 | 生命周期与清理策略 |
| :--- | :--- | :--- |
| 原始上传文档 | `minio://knowledge-documents/{user_id}/{kb_id}/{doc_id}{ext}` | 上传落库失败立即同步补偿删除；删除文档/知识库时经 Outbox `q.resource.cleanup` 幂等删除 |
| 解析总页数标记 | `_checkpoints/{doc_id}/pages.txt` | 入库成功（`ready`）后清理前缀；删除文档/知识库时随前缀一并清理 |
| PDF 分批解析断点 | `_checkpoints/{doc_id}/{start:010d}-{end:010d}.md` | 连续批次提交，支持 Worker 崩溃/停机续传；入库成功后清理 |
| 解析原文 / 修复后正文 | `_checkpoints/{doc_id}/raw.md`、`_checkpoints/{doc_id}/parsed.md` | 供 `document_repair` 与代际切换复用；入库成功后清理 |

### 3.3 Milvus Collection Schema

沿用历史**按向量模型代际独立分集合**策略，防止不同维度或更换上游模型的向量混排：

- **Collection 命名**：`{MILVUS_COLLECTION_PREFIX}_v3_{sha256("{base}/{model_name}/{catalog_id}")[0..24]}`（默认前缀 `kb_chunks`）
- **Schema 字段**：
  - `chunk_id`：`VARCHAR(96)`，Primary Key（`{doc_id}:{parent_id}:{child_idx}`）
  - `user_id`：`INT64`（**标量强制多租户隔离字段，每次查询必须带 `user_id == {uid}`**）
  - `kb_id`：`VARCHAR(64)`（标量过滤）
  - `doc_id`：`VARCHAR(64)`（标量过滤与按文档清理）
  - `parent_id`：`VARCHAR(64)`（回表 PG `knowledge.parent_chunks.id`）
  - `doc_title`：`VARCHAR(256)`
  - `page_number`：`INT32`、`paragraph_start`：`INT32`、`paragraph_end`：`INT32`
  - `section_heading`：`VARCHAR(256)`
  - `raw_text`：`VARCHAR(8192)`（原始子块文本）
  - `contextualized_text`：`VARCHAR(8500)`（`[上下文: <=50字]\n{raw_text}`，用于稠密向量化与中文 BM25 分词）
  - `dense_vector`：`FLOAT_VECTOR(dim)`，索引 `HNSW`，度量 `COSINE`
  - `sparse_vector`：`SPARSE_FLOAT_VECTOR`，索引 `SPARSE_INVERTED_INDEX`，度量 `IP`（支持 Milvus 内建中文 BM25 Function 或 BGE-M3 稀疏权重）

### 3.4 Redis 缓存与 Streams Key 规范

| Key 模式 | 数据结构 | TTL / 策略 | 用途 |
| :--- | :--- | :--- | :--- |
| `ratelimit:knowledge-upload:{user_id}` | String / ZSet | 60s 滑动窗口 | 限制单用户每分钟文档上传次数 |
| `idempotency:knowledge:{scope}:{user_id}:{key}` | String (JSON) | 24h | 创建知识库与文档上传接口的 `Idempotency-Key` 去重 |
| `stream:knowledge:events:{user_id}` | Redis Stream | `MAXLEN ~ 200` | 推送 `knowledge_ready` / `knowledge_changed` 事件，支持 `Last-Event-ID` 断线续传 |

---

## 4. Web & Android 统一接口契约

所有接口除健康检查外均需 `Authorization: Bearer <access_token>`，所有写操作与查询均强制按 Token 中的 `user_id` 做数据隔离。

### 4.1 路由清单（统一 REST + 兼容旧路径策略）

| 方法与路径 | 说明 | 请求体 / 参数 | 响应体 / 状态码 |
| :--- | :--- | :--- | :--- |
| `GET /api/knowledge/bases`（别名 `GET /api/knowledge/list`） | 获取当前用户知识库及文档列表 | 无 | `200`：`KnowledgeBaseItem[]`（`list` 别名兼容返回 `{ items: KnowledgeBaseItem[] }` 或统一数组） |
| `POST /api/knowledge/bases` | 新建知识库（支持 `Idempotency-Key`） | `{ name, description? }` | `201`：`KnowledgeBaseItem` |
| `PATCH /api/knowledge/bases/{kb_id}` | 更新知识库名称与描述 | `{ name, description? }` | `200`：`KnowledgeBaseItem` |
| `PUT /api/knowledge/bases/{kb_id}/config` | 更新知识库默认分块与检索配置 | `KnowledgeRetrievalConfig` | `200`：`KnowledgeBaseItem` |
| `DELETE /api/knowledge/bases/{kb_id}` | 删除知识库（触发 Outbox 级联清理） | 无 | `200`：`{ deleted: true }` |
| `GET /api/knowledge/bases/{kb_id}/documents` | 获取指定知识库文档列表 | 无 | `200`：`KnowledgeDocumentItem[]` |
| `POST /api/knowledge/bases/{kb_id}/documents` | 上传待入库文档（`multipart/form-data`，支持 `Idempotency-Key`） | Form：`file`（PDF/DOCX/MD/TXT） | `201`：`KnowledgeDocumentItem`（`status="uploaded"`） |
| `POST /api/knowledge/documents/{doc_id}/recommend-chunking` | 推荐单文档分块策略 | 无 | `200`：`{ chunking: ChunkingConfig, reason: string }` |
| `POST /api/knowledge/documents/{doc_id}/ingest` | 确认文档入库（入队 `ingestion_jobs` + Outbox） | `{ chunking?, embedding_model? }` | `202`：`KnowledgeDocumentItem`（`status="processing", ingest_stage="queued"`） |
| `POST /api/knowledge/documents/{doc_id}/retry` | 重试失败文档入库 | `{ embedding_model? }` | `202`：`KnowledgeDocumentItem` |
| `PATCH /api/knowledge/documents/{doc_id}` | 启用或停用文档检索 | `{ enabled: boolean }` | `200`：`KnowledgeDocumentItem` |
| `DELETE /api/knowledge/bases/{kb_id}/documents/{doc_id}` | 删除单个文档（触发 Outbox 级联清理） | 无 | `200`：`{ deleted: true }` |
| `POST /api/knowledge/bases/{kb_id}/search`（跨库 `POST /api/knowledge/retrieve`） | 混合检索与重排预览（仅限文本通道） | `{ query, kb_ids?, top_k?, alpha?, hybrid_bm25?, rerank_enabled? }` | `200`：`{ query, kb_id?, elapsed_ms, hits: RetrievedChunkItem[] }` |
| `GET /api/knowledge/events` | SSE 订阅用户级知识库入库状态变更（支持 `Last-Event-ID`） | Query/Header Token | `200 text/event-stream`：`knowledge_ready` / `knowledge_changed` / `: keepalive`（25s） |
| `GET /api/knowledge/settings` | 获取当前用户 MinerU 解析设置（SEC-02） | Header：`X-Client-Pubkey` | `200`：`{ has_mineru_token, mineru_token: "enc:v1:..." \| null, updated_at }` |
| `POST /api/knowledge/settings` | 更新或清除用户 MinerU Token（SEC-02） | `{ mineru_token: string }` + Header `X-Client-Pubkey` | `200`：同上 |

### 4.2 关键数据结构与错误码

- **`RetrievedChunkItem`**：`{ chunk_id, parent_id, kb_id, doc_id, doc_title, file_name, page_number, paragraph_start, paragraph_end, section_path, content, dense_score, sparse_score, rrf_score, rerank_score }`
- **标准错误码**：
  - `400 INVALID_JSON` / `INVALID_CHUNKING_CONFIG`（如 `child_chunk_overlap >= child_chunk_size`）
  - `400 INVALID_CLIENT_PUBKEY`（SEC-02 公钥非法或弱密钥，Fail-Closed）
  - `403 VOICE_CHANNEL_FORBIDDEN`（禁止在语音通道调用知识库检索）
  - `404 KB_NOT_FOUND` / `DOCUMENT_NOT_FOUND`
  - `409 DOCUMENT_NOT_UPLOADED` / `DOCUMENT_SOURCE_MISSING` / `INGESTION_ALREADY_ACTIVE`
  - `413 FILE_TOO_LARGE`（超过 `MAX_UPLOAD_SIZE_BYTES`，默认 50MB）
  - `422 UNSUPPORTED_FILE_TYPE` / `EMPTY_DOCUMENT`
  - `429 RATE_LIMITED`（超出上传限流）
  - `503 OBJECT_STORAGE_UNAVAILABLE` / `VECTOR_STORE_UNAVAILABLE` / `CHUNKING_RECOMMENDATION_UNAVAILABLE`

---

## 5. 关键流程、状态机与边界红线

### 5.1 目标代码文件拆分落点

| 层级 | 文件路径 | 职责 |
| :--- | :--- | :--- |
| Rust 推理库 | `crates/ai-runtime/src/rag.rs` | 通道守卫、父子分块器、`<=50` 字上下文前缀、RRF 融合与 `HybridRagPipeline` |
| Rust 生产适配器 | `crates/ai-runtime/src/prod_adapters.rs` | `MilvusHttpHybridStore`（补齐 `user_id` 强制过滤与按过滤条件删除）、`MinerUHttpParser`、`OpenAiEmbeddingClient`、`RerankerHttpClient` |
| Rust 后台任务 | `crates/ai-runtime/src/workers.rs` | `KnowledgeIngestWorker` 对接 `knowledge.ingestion_jobs` 租约续期与 MinIO 断点恢复 |
| Rust 网关控制面 | `crates/gateway-server/src/knowledge.rs`（新增） | `KnowledgeService`、`KnowledgeDocumentService`、PG Repository、Multipart 上传与 Outbox 清理编排 |
| Rust 网关路由 | `crates/gateway-server/src/http.rs` | 替换空桩，挂载 `/api/knowledge/*` 全量路由与 `/api/knowledge/events` SSE |
| Web 前端 | `frontend/src/features/knowledge/` | 拆分 `KnowledgeBaseSidebar.tsx`、`KnowledgeDocumentList.tsx`、`DocumentIngestDialog.tsx`、`KnowledgeRetrievePanel.tsx`、`KnowledgeSettings.tsx` 及 `knowledgeApi.ts` |

### 5.2 文档与入库作业双状态机

```text
[knowledge.documents.status]
  uploaded --(确认入库 POST /ingest)--> processing --(全部子块写Milvus + 父块落PG)--> ready
     |                                      |                                          |
     +--(删除)--> [Outbox清理MinIO]         +--(解析/向量化异常)--> failed --(重试)--> processing
                                                                      |
                                                                      +--(删除)--> [Outbox清理]

[knowledge.ingestion_jobs.status]
  queued --(SKIP LOCKED + advisory_lock + 60s lease)--> parsing --(raw.md -> repair -> parsed.md)--> indexing
    ^                                                      |                                           |
    |                                             (ParsePaused /                               (全部批次写入完成
    +----------(GenerationChanged / 主动停机重排)----------+                                    + catalog_id复核)
                                                                                                       |
                                                                               succeeded <---(短事务原子提交)---> failed
```

### 5.3 核心边界红线与资源预算

1. **语音通道绝对隔离**：`ChatChannel::Voice` 传入检索管线时直接返回 `RagError::VoiceChannelForbidden`，不发任何 Milvus/Embedding 网络请求。
2. **多租户零越权**：所有 PG 查询必带 `WHERE user_id = $1`；所有 Milvus 检索必带 `user_id == {user_id}`；子块回表 PG 时校验 `knowledge.documents.status = 'ready' AND enabled = true AND user_id = $1`。
3. **长外部 I/O 禁止持 DB 行锁**：上传 MinIO、调用 MinerU、LLM 修复与批量写入 Milvus（每批 `<=200` 条）期间不得持有 PostgreSQL `FOR UPDATE` 行锁，仅依赖会话级 `pg_try_advisory_lock` + 60s 租约（15s 心跳续期）。
4. **模型代际切换防脏读**：终态提交前在短事务内按固定锁序（`model_catalog.models` -> `knowledge.bases` -> `knowledge.documents` -> `knowledge.ingestion_jobs`）复核 `catalog_id`；若代际已变则清理已写旧向量并重排至新代际，保留 MinIO `parsed.md` 避免重复解析。
5. **延迟与资源预算**：
   - 混合检索 P95 端到端延迟 `< 600ms`（Embedding `<150ms` + Milvus Dense/Sparse 并发召回 `<80ms` + PG 父块回表 `<20ms` + Reranker `<250ms`）。
   - 入库单批次向量化 `<=200` 子块；文档修复单段 `<=5000` 字符，保留率安全护栏 `[0.45, 1.85]`；上下文前缀严格截断 `<=50` Unicode 字符。

---

## 6. 验收标准与测试矩阵

| 测试层次 | 用例编号与场景 | 预期结果 |
| :--- | :--- | :--- |
| **单元测试 (`ai-runtime`)** | `UT-RAG-01`：`ChatChannel::Voice` 调用 `HybridRagPipeline::retrieve` 与 `MilvusHttpHybridStore::hybrid_search` | 100% 返回 `Err(RagError::VoiceChannelForbidden)`，0 网络请求 |
| **单元测试 (`ai-runtime`)** | `UT-RAG-02`：`ParentChildChunker` + `DefaultContextSummarizer` 切分中文长文档 | 每条子块 `context_prefix.chars().count() <= 50`，`SourceAnchor` 页码与起止段落精确匹配 |
| **单元测试 (`ai-runtime`)** | `UT-RAG-03`：`reciprocal_rank_fusion` 融合稠密与稀疏命中 | 双路均命中的分块排名高于单路命中，分数严格符合 `sum(1/(60+rank))` |
| **单元测试 (`ai-runtime`)** | `UT-RAG-04`：`DocumentRepairer` 安全护栏校验 | LLM 输出过短（`<45%`）或过度扩写（`>185%`）时自动丢弃修复结果并保留原文 |
| **集成测试 (`gateway-server`)** | `IT-KB-01`：SEC-02 `GET/POST /api/knowledge/settings` | 携带合法 `X-Client-Pubkey` 返回 `enc:v1:...` 密文；缺公钥返回 `mineru_token: null`；弱公钥返回 `400 INVALID_CLIENT_PUBKEY` |
| **集成测试 (`gateway-server`)** | `IT-KB-02`：上传文件至 MinIO 后模拟 PG 写库失败 | 事务回滚且 MinIO 对象被同步补偿删除，不留孤儿文件 |
| **集成测试 (`gateway-server`)** | `IT-KB-03`：多 Worker 并发领取 `knowledge.ingestion_jobs` 与租约过期接管 | `SKIP LOCKED` + `advisory_lock` 保证同一文档仅被 1 个 Worker 执行；租约失效后旧 Worker 提交返回 `LeaseLost` 且不覆盖新状态 |
| **集成测试 (`gateway-server`)** | `IT-KB-04`：删除文档/知识库触发 `q.resource.cleanup` 幂等清理 | 事务写入 `infra.outbox_events`，消费者清理全部新旧代际 Milvus 向量 + MinIO 原文件 + `_checkpoints/{doc_id}/`；重复投递返回 `DuplicateSkipped` |
| **端到端验收 (Web + Android)** | `E2E-KB-01`：上传 PDF → 推荐分块 → 确认入库 → SSE 进度实时推送 → 混合检索预览 | 页面无需手动刷新即从 `uploaded` → `parsing` → `indexing` → `ready`，检索命中展示精确页码与段落预览 |
| **端到端验收 (多租户安全)** | `E2E-KB-02`：用户 A 与用户 B 各自入库同名文档并互相探测检索/删除 | 跨租户检索 0 泄露，跨租户删除/修改返回 `404` |
