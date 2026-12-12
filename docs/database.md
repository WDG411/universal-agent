# agent-react 数据库架构设计

本文描述当前 PostgreSQL 7 个 Schema（6 个业务 Schema：`identity`、`conversation`、`knowledge`、`model_catalog`、`system`、`infra`，以及 `checkpoint`）的业务表与 3 张检查点表。检查点结构对应本地安装的 `langgraph-checkpoint-postgres 3.2.1`。Milvus 字段和索引以本地基础集合的只读检查结果为例。

## 1. 数据存放位置

| 存储 | 职责 | 主要读取方 |
| --- | --- | --- |
| PostgreSQL `identity` | 用户、可逆加密口令、RBAC 角色权限、登录会话和私有复刻音色 | 登录、鉴权、控制台和语音对话 |
| PostgreSQL `conversation` | 会话归属、标题、SSE 执行尝试 | 导航、运行服务 |
| PostgreSQL `knowledge` | 库配置、向量模型绑定、用户级解析设置（加密 MinerU Token）、文档、历次入库尝试和父块正文 | 知识库服务、入库 Worker、RAG 回表 |
| PostgreSQL `model_catalog` | 平台连接、模型参数、职责绑定与目录版本 | 设置控制台和运行时 |
| PostgreSQL `system` | 全局系统治理配置（`system.settings`）、系统公告（`system.announcements`）、发信邮箱池（`system.mail_accounts`）、日维度指标（`system.daily_metrics`）与迁移记录（`system.schema_migrations`） | 管理员控制台、公开鉴权开关、发信调度与工作台顶部公告横幅 |
| PostgreSQL `infra` | 事务性发件箱（`infra.outbox_events`）与 MQ 消费幂等去重记录（`infra.consumed_events`） | Outbox Relay 与 RabbitMQ 异步消费者 |
| PostgreSQL `checkpoint` | LangGraph 快照与任务待写记录，承载对话消息、执行过程、未决 HITL 和来源快照 | LangGraph 继续执行、历史与诊断接口 |
| Milvus | 子块正文、稠密向量、BM25 稀疏向量、用于归属过滤及回表的标量字段 | RAG 检索器 |
| MinIO 业务对象桶 | 知识库上传原文件、长 PDF 解析断点（`_checkpoints/{doc_id}/`）、自有音色压缩包及 `system/` 离线语音模型 | 知识库 API / Worker、语音服务 |
| etcd / MinIO | Milvus 的元数据与对象数据，由 Milvus 管理 | Milvus |

模型目录和角色默认值来自 PostgreSQL，每个平台可保存独立 Base URL 和加密的 API Key，同一平台提供多个模型。默认地址可由部署环境提供；云端模型 API Key、SMTP 发信密码与个人 MinerU Token 均通过 `app/core/crypto.py`（Fernet 对称加密）按账号/配置可逆加密保存在 PostgreSQL，用户账号密码通过 `app/core/security.py`（`AES-256-GCM`）可逆加密保存，服务端不提供公共凭证兜底。知识库的向量模型保存在独立列中，对话覆盖值保存在当前轮次的检查点上下文。JWT 由 API 签发并在请求时校验，登录状态依赖 `identity.users` 的当前账号状态。

### 业务表关系

图中的连线均表示**逻辑外键**（全库不声明物理 `FOREIGN KEY` / `REFERENCES` 约束，由 `backend/tests/test_db_orm_alignment.py` 自动化门禁守护）。用户、会话、知识库、文档与角色的关联一致性及级联清理均在后端应用层数据库事务中显式完成。平台和模型的引用校验在服务层阻止删除仍被使用的配置；文档的 `(kb_id, user_id)` 归属一致性由应用层校验；父块按 `doc_id` 关联文档，检索回表时取得归属与文件名。

```mermaid
erDiagram
    users ||--o{ sessions : authenticates
    sessions ||--o{ refresh_tokens : rotates
    users ||--o{ threads : owns
    users ||--o{ voice_profiles : owns
    users ||--o{ platforms : owns
    users ||--o| user_settings : configures
    threads ||--o{ run_attempts : has
    users ||--o{ bases : owns
    platforms ||--o{ models : provides
    models ||--o{ role_bindings : serves
    models ||--o{ voice_profiles : synthesizes
    bases ||--o{ documents : contains
    documents ||--o{ ingestion_jobs : queues
    documents ||--o{ parent_chunks : yields
```

| 跨存储关联 | 匹配规则 |
| --- | --- |
| 会话 → 图检查点 | `conversation.threads.id` 转成标准带连字符 UUID 字符串，作为 `checkpoint.*.thread_id`。 |
| SSE 执行 → 尝试记录 | SSE `run_id` 是 `conversation.run_attempts.id` 的 32 个十六进制字符组成的无连字符表示。一次发送或一次恢复各有一个 ID。 |
| 子块 → 父块 | Milvus `parent_id` 是 `knowledge.parent_chunks.id` 的字符串表示。多个子块可回到同一个父块。 |
| 文档 → 原文件 | `knowledge.documents.storage_path` 指向对象存储 URI，正常格式为 `minio://{bucket}/{user_id}/{kb_id}/{doc_id}{ext}`（兼容存量本地文件路径）。 |

跨存储关联与业务表级联清理均由后端应用层事务显式维护（详见 [7.4 全库逻辑外键规范](#74-全库逻辑外键规范已落地)）。

## 2. PostgreSQL 业务表字段字典

下面的「默认值」指数据库默认值。表中「必填」等同于 `NOT NULL`，主键隐含非空。UUID 由应用生成。时间字段使用 `timestamptz`。带 `updated_at` 的业务表在插入时使用数据库当前时间，之后由 ORM 或应用刷新；直接执行 SQL 更新数据时需要显式写入相应的更新时间。

### 2.1 `identity.users` — 用户账号

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `id` | `bigint` | 主键，`GENERATED ALWAYS AS IDENTITY` | 账号标识。JWT 的 `sub` 存它的字符串形式，也是会话和知识库的归属键。 |
| `username` | `varchar(80)` | 必填，唯一 | 登录用户名。注册和登录都会去掉首尾空白，数据库唯一约束防止并发重复注册。 |
| `email` | `varchar(255)` | 必填，唯一，CHECK 限定非空且全小写（`ck_users_email_lowercase`） | 账号绑定邮箱，注册前支持实时查重并强制校验 6 位 Redis 邮箱验证码。 |
| `password_hash` | `varchar(255)` | 必填 | **显式架构决策（SEC-01）**：采用基于 `APP_SECRET_KEY` 的 `AES-256-GCM` 可逆加密密文（`aesgcm$` 前缀），用于支持管理员控制台通过 `X-Client-Pubkey` 混合信封加密按需查看用户密码（未带公钥时接口返回 `null`，绝不明文回退）。 |
| `status` | `varchar(30)` | 必填，默认 `active`，CHECK 限定 `active / disabled` | 账号状态。登录与 JWT 鉴权均要求值为 `active`。 |
| `last_login_at` | `timestamptz` | 可空 | 最近一次登录成功时间；触发器 `trg_users_touch_updated_at` 显式忽略仅更新 `last_login_at` 的写入，避免误刷新 `updated_at`。 |
| `created_at` | `timestamptz` | 必填，默认当前时间 | 账号创建时间。 |
| `updated_at` | `timestamptz` | 必填，默认当前时间 | 账号记录最后更新时间。 |

### RBAC 角色与权限表

- `identity.roles`：内置系统角色（`admin`、`user`），主键 `code`。
- `identity.permissions`：权限点定义（如 `console:access`、`console:users:read`），主键 `code`。
- `identity.role_permissions`：角色与权限点逻辑关联（`admin` 绑定系统管理权限，`user` 无管理权限）。
- `identity.user_roles`：用户与角色逻辑关联（由应用层事务在删除用户/角色时显式级联清理）；注册默认仅写入 `user`，管理员通过数据库手动插入 `('user_id', 'admin')` 赋予。

### 登录会话与刷新凭证

`identity.sessions` 管理单次设备登录。字段 `id` 对应 JWT 的 `sid`，`user_id` 指向账号，`created_at` 记录登录时间，`expires_at` 限制整个家族的期限，`revoked_at` 保存撤销时间。

`identity.refresh_tokens` 管理该家族的刷新链。字段 `token_hash` 保存随机凭证摘要，`session_id` 关联登录会话，`issued_at` 记录发放时间，`used_at` 标记旧凭证已消费。Redis 保存带 TTL 的会话缓存与限流依据，PostgreSQL 裁决请求授权。

### 私有复刻音色

`identity.voice_profiles` 使用 UUID `id` 标识音色。每条记录保存 `user_id`、`model_id`、音色名称 `name`、百炼的 `upstream_voice_id`、创建时间 `created_at` 和 `pending / ready / failed` 状态。应用层按 `user_id` 做归属隔离，并在删除或修改语音模型前校验 `model_id` 引用。语音录入和播报的音频数据随请求处理。

### 2.2 `conversation.threads` — 会话元数据

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `id` | `uuid` | 主键 | 会话 ID。API 用它定位会话，LangGraph 用其字符串形式定位检查点。 |
| `user_id` | `bigint` | 必填，逻辑外键 → `identity.users.id` | 会话所有者，用于列表筛选和归属检查。 |
| `title` | `varchar(200)` | 必填，默认 `新会话` | 侧栏展示的会话标题。 |
| `title_source` | `varchar(20)` | 必填，默认 `default`，CHECK 限定 `default / auto / user` | 标题来源。默认标题可被首轮自动命名覆盖；`auto` 表示模型生成，`user` 表示创建时指定或手动重命名。 |
| `pinned_at` | `timestamptz` | 可空，默认 `NULL` | 置顶时间戳（`NULL` 表示未置顶；非空时侧栏按 `pinned_at DESC NULLS LAST, updated_at DESC` 排在顶部）。 |
| `created_at` | `timestamptz` | 必填，默认当前时间 | 会话创建时间。 |
| `updated_at` | `timestamptz` | 必填，默认当前时间 | 会话最后活跃或更新的时间。触发器 `trg_threads_touch_updated_at` 仅在 `title / title_source` 变更时自动刷新（ORM 已移除 `onupdate=func.now()`），置顶/取消置顶不会篡改活跃时间。 |

### 2.3 `conversation.run_attempts` — 执行尝试

每次实际开启的发送或恢复流各写一条尝试。一轮对话经历 HITL 后，一个会话会出现多条相关尝试，图状态仍从同一个会话键读取。

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `id` | `uuid` | 主键 | 本次执行尝试的 ID。SSE 使用同一个 UUID 的无连字符形式作为 `run_id`。 |
| `thread_id` | `uuid` | 必填，逻辑外键 → `conversation.threads.id` | 本次发送或恢复所属的会话。 |
| `user_id` | `bigint` | 必填（v2 收紧为 `NOT NULL`），逻辑外键 → `identity.users.id` | 归属账号，供流式续传鉴权、数据大屏聚合与删号清理直接过滤，免 JOIN `conversation.threads`。 |
| `graph_version` | `text` | 必填 | 本次使用的图版本，当前主图为 `orchestrator-4`（语音流式对话为 `voice-orchestrator-1`）。 |
| `operation` | `varchar(16)` | 必填，CHECK 限定 `start / resume` | 操作类型。应用写入 `start`（新一轮）或 `resume`（恢复）。 |
| `status` | `varchar(16)` | 必填，CHECK 见下方 | 请求级执行状态。写入时为 `running`，收尾时记录终态。 |
| `error_code` | `varchar(64)` | 可空 | 异常终态时的结构化错误码。 |
| `error_message` | `varchar(1000)` | 可空 | 异常终态时的错误摘要。 |
| `created_at` | `timestamptz` | 必填，默认当前时间 | 尝试记录创建时间，略早于对话流开始派发事件。 |
| `finished_at` | `timestamptz` | 可空 | 终态写入时间。约束保证仅 `running` 阶段为空，且满足 `finished_at >= created_at`。 |

`status` 取值为 `running`、`completed`（完成）、`interrupted`（等待人工输入）、`cancelled`（连接提前退出等取消场景）和 `error`（异常）。收尾仅更新仍处于 `running` 的行。判断是否仍可恢复时，服务查询最新图检查点中的未决中断。

### 2.4 `knowledge.bases` — 知识库

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `id` | `uuid` | 主键 | 知识库标识。挂载 `kb_ids`、文档归属和 Milvus 检索过滤都用此 ID。 |
| `user_id` | `bigint` | 必填，逻辑外键 → `identity.users.id` | 知识库所有者，用于业务鉴权和检索范围计算。 |
| `name` | `varchar(120)` | 必填 | 知识库显示名称。 |
| `description` | `varchar(500)` | 必填，默认空字符串 | 用户填写的知识库用途说明。 |
| `embedding_model` | `text` | 必填，默认空字符串 `''`（允许留空） | 可选的默认向量模型偏好（逻辑外键 → `model_catalog.models.id`）；v2.0 基线（`01-schema.sql`）允许留空，留空时入库按文档显式参数或全局默认向量职责选取，具体索引向量模型按文档独立记录于 `knowledge.ingestion_jobs.embedding_model`。 |
| `config` | `jsonb` | 必填，JSON 对象 | 当前默认分块与检索参数。内部字段见 [知识库配置](#knowledge-config)。 |
| `rerank_model` | `text` | 可空，持久化生成列（`GENERATED ALWAYS AS (NULLIF(config->>'rerank_model', '')) STORED`） | 从 `config` 提取的重排模型 ID，供索引与模型引用守卫快速查询。 |
| `created_at` | `timestamptz` | 必填，默认当前时间 | 知识库创建时间。 |
| `updated_at` | `timestamptz` | 必填，默认当前时间 | 名称/描述更新、配置更新或文档入库成功等操作刷新该值。用于知识库列表排序，以及未挂载时选取检索默认配置。 |

### 2.5 `knowledge.documents` — 文档与入库状态

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `id` | `uuid` | 主键 | 文档 ID。上传时生成，确认、失败重试、切片和删除沿用它。 |
| `kb_id` | `uuid` | 必填，逻辑外键 → `knowledge.bases.id` | 所属知识库。 |
| `user_id` | `bigint` | 必填，逻辑外键 → `identity.users.id` | 文档所有者，由应用层保证文档与目标知识库同属一个账号。 |
| `file_name` | `varchar(255)` | 必填 | 上传文件的基本名称，保留扩展名，用于列表和来源展示。 |
| `file_type` | `varchar(30)` | 必填 | 由扩展名归类并规范为大写，例如 `PDF`、`DOCX` 或 `TXT`。 |
| `size_bytes` | `bigint` | 必填，CHECK 要求大于 0 | 原文件的实际字节数，由上传时累计。 |
| `storage_path` | `text` | 必填，唯一 | 原文件对象存储 URI（`minio://{bucket}/...`，兼容存量本地路径），解析、策略建议、重试与删除使用。 |
| `enabled` | `boolean` | 必填，默认 `true` | 召回开关。回表时要求 `enabled = true` 且 `status = 'ready'`。关闭后保留切片和向量。 |
| `status` | `varchar(30)` | 必填，默认 `uploaded`，CHECK 见下方 | 从上传到索引完成的文档状态。数据库约束要求 `ready` 有正的父子块计数，其他状态计数为零。 |
| `parent_chunks` | `integer` | 必填，默认 `0` | 最近一次成功入库写入的父块数量。 |
| `child_chunks` | `integer` | 必填，默认 `0` | 最近一次成功入库生成的 Milvus 子块数量。 |
| `created_at` | `timestamptz` | 必填，默认当前时间 | 文档上传记录创建时间，API 对外名为 `uploaded_at`。 |
| `updated_at` | `timestamptz` | 必填，默认当前时间 | 文档行最后一次状态或开关更新的时间。单批 PDF 的页数进度可仅更新解析检查点。 |

| `status` | 含义 |
| --- | --- |
| `uploaded` | 原文件已保存，等待用户确认。LLM 分块建议可以在此状态调用，建议本身不入库。 |
| `processing` | 已确认并提交，阶段从 `queued` 经过 `parsing` 到 `indexing`。正常停机暂停时可回到 `queued`。 |
| `ready` | 向量已写入，父块、计数和就绪状态已提交，可参与召回。 |
| `failed` | 入库失败，记录错误。用户重试后恢复为 `processing / queued`。 |

<a id="knowledge-config"></a>

#### 知识库默认配置的 JSONB 字段

下面的默认值由应用初始化新知识库时写入。PostgreSQL 负责保存 JSONB，字段类型、枚举和数值范围由 Pydantic 和业务服务校验。

| JSON 键 | 类型、默认值和范围 | 作用 |
| --- | --- | --- |
| `chunk_strategy` | 字符串，默认 `parent_child_markdown`，可选 `recursive_character` | 前者按 Markdown 标题组织父块，后者按字符和分隔符划分，子块随后递归生成。 |
| `child_chunk_size` | 整数，默认 `500`，范围 128–2,000 | 子块的目标最大字符数。标题前缀也占用这个长度预算。 |
| `child_chunk_overlap` | 整数，默认 `50`，范围 0–500，且小于 `child_chunk_size` | 相邻子块的目标重叠字符数。切分时还会按正文剩余预算收紧。 |
| `hybrid_bm25` | 布尔值，默认 `true` | 控制稠密向量与 BM25 混合召回。关闭时仅用稠密向量得分排名。 |
| `rerank_enabled` | 布尔值，新建默认 `false` | 是否对已召回并聚合的父块候选按原问题重排。 |
| `rerank_model` | 字符串，新建默认 `""`（空字符串） | 用于父块重排的模型 ID；开启重排时指向具体模型或由请求级模型覆盖指定。 |
| `top_k` | 整数，默认 `4`，范围 1–20 | 目标返回父块数。工具或召回测试显式指定的值优先，实际返回可以更少。 |
| `query_strategy` | 字符串，默认 `single`，可选 `multi_query` | `single` 用原问题召回，`multi_query` 可额外生成至多两条查询并融合结果。 |

`config` 是知识库当前默认值。Worker 使用入库尝试冻结的 `chunking`、`embedding_model` 和目标 `catalog_id`。线上检索使用知识库当前检索参数和请求覆盖值。v2.0 基线（`01-schema.sql`）已解除知识库切换默认向量模型的限制：库级 `embedding_model` 仅作为新建入库的默认偏好，已入库文档各自在 `knowledge.ingestion_jobs.embedding_model` 记录实际向量模型，召回时按文档所属模型分别访问对应集合并执行多集合 RRF 融合。

### 2.6 `knowledge.ingestion_jobs` — 入库执行尝试

每次确认或重试各保存一行。列表通过同一条 SQL 取文档和最新尝试，向 API 投影原有的 `ingest_stage` 与 `error_message`。

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `id` | `bigint` | 主键，`GENERATED ALWAYS AS IDENTITY` | 尝试 ID。按文档取最大 ID 即最新尝试。 |
| `doc_id` | `uuid` | 必填，逻辑外键 → `knowledge.documents.id` | 被处理的文档。 |
| `user_id` | `bigint` | 必填，逻辑外键 → `identity.users.id` | 任务所属账号，用于多租户维度的向量模型历史引用校验。 |
| `status` | `varchar(16)` | 必填，默认 `queued`，CHECK 限定取值 | `queued` 排队，`parsing` 解析，`indexing` 写索引，`succeeded` 成功，`failed` 失败。每个文档最多有一条处于前三种状态的任务。 |
| `chunking` | `jsonb` | 必填，JSON 对象 | 确认时冻结的 `chunk_strategy`、`child_chunk_size`、`child_chunk_overlap`。重试复制上一条尝试的值。 |
| `reuse_parent_chunks` | `boolean` | 必填，默认 `false` | 向量模型变更触发的重建从既有父块生成子块，跳过 OCR 并保留引用 ID。 |
| `embedding_model` | `text` | 必填、非空字符串 | 本次写入 Milvus 所用的向量模型（逻辑外键 → `model_catalog.models.id`）。重试沿用上一条尝试或显式覆盖。 |
| `catalog_id` | `uuid` | 可空 | 本次写入的目标向量模型代际标识（对应 `model_catalog.models.catalog_id`）。 |
| `lease_token` | `uuid` | 可空 | Worker 每次领取任务时签发的所有权凭证，发布前用于防止并发覆盖。 |
| `lease_until` | `timestamptz` | 可空 | 租约到期时间；Worker 崩溃超时后允许其他 Worker 重新领取回收。 |
| `error_message` | `varchar(1000)` | 失败时必填，其他状态为空 | 保留这一次失败的原因，重试时旧记录继续可查。 |
| `queued_at` | `timestamptz` | 必填，默认当前时间 | 进入队列的时间，是消费顺序的首要排序键。 |
| `started_at` | `timestamptz` | 排队时可空 | 首次开始处理的时间。进程停机回到排队时保留原值。 |
| `finished_at` | `timestamptz` | 仅终态必填 | 这次尝试完成或失败的时间。 |

入库领取使用 `lease_token` 确认 Worker 所有权，`lease_until` 保存数据库侧到期时间。索引写入目标由 `catalog_id` 标识。在途模型切换可重新排队同一任务并更新目标代际。

### 2.7 `knowledge.parent_chunks` — RAG 父语义块

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `id` | `uuid` | 主键 | 父块 ID，在切分时生成。Milvus 子块的 `parent_id` 和回答里的引用标记使用同一 ID。 |
| `doc_id` | `uuid` | 必填，逻辑外键 → `knowledge.documents.id` | 父块所属文档，用于关联文档可用状态及重新替换该文档的父块。 |
| `chunk_index` | `integer` | 必填，默认 `0`，CHECK `>= 0` | 文档内确定性父块序号，与 `doc_id` 共同组成唯一索引 `ux_parent_chunks_doc_index`。 |
| `section_path` | `text[]` | 必填，默认空数组 | 从外到内的章节标题，如 `["第 2 章", "2.1 基础"]`。字符切分或无标题时可为空。 |
| `content` | `text` | 必填 | 父块正文，供模型阅读上下文、父块重排和引用预览。 |
| `created_at` | `timestamptz` | 必填，默认当前时间 | 当前父块持久化时间。 |

### 2.8 `knowledge.user_settings` — 用户级知识库解析设置

用于多租户隔离保存各账号的个人 MinerU API Token，服务端不提供公共 `MINERU_TOKEN` 环境变量兜底。

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `user_id` | `bigint` | 主键，逻辑外键 → `identity.users.id` | 配置所属账号，删除用户时由应用层事务显式清理。 |
| `mineru_token_ciphertext` | `bytea` | 可空 | 使用 `app/core/crypto.py`（Fernet）可逆加密后的个人 MinerU API Token；清除时置空。 |
| `created_at` | `timestamptz` | 必填，默认当前时间 | 记录首次创建时间。 |
| `updated_at` | `timestamptz` | 必填，默认当前时间 | Token 最后更新时间。 |

### 2.9 业务索引

v2.0 基线（`01-schema.sql` 与 `001_v2_schema_cleanup.sql`）已清理被主键左前缀或复合索引覆盖的冗余索引（`checkpoint.*_thread_id_idx`、`conversation.ix_threads_owner_activity`）及历史冗余复合 `UNIQUE` 约束，并固化高频查询与后台清理任务的部分/复合索引：

| 索引 | 字段或条件 | 服务的查询和约束 |
| --- | --- | --- |
| `users_username_key` | `(username)`，唯一 | 登录查找账号及注册去重。 |
| `users_email_key` | `(email)`，唯一 | 注册邮箱实时查重与唯一性约束。 |
| `ix_users_created_at` | `(created_at)` | 控制台按时间范围统计新增用户与列表排序。 |
| `ix_sessions_owner` | `(user_id)` | 查询与撤销用户登录会话。 |
| `ix_sessions_expires_at` | `(expires_at)` | 定期清理过期会话。 |
| `ix_sessions_owner_active_expires` | `(user_id, expires_at DESC) WHERE revoked_at IS NULL` | 快速查询用户当前有效活跃会话。 |
| `ix_sessions_revoked_at` | `(revoked_at) WHERE revoked_at IS NOT NULL` | 后台定时清理已撤销会话记录。 |
| `ix_refresh_tokens_session` | `(session_id)` | 按会话查找与撤销刷新令牌链。 |
| `ix_refresh_tokens_used_at` | `(used_at) WHERE used_at IS NOT NULL` | 后台定时回收已消费的历史刷新令牌。 |
| `ix_voice_profiles_owner` | `(user_id, created_at DESC)` | 按创建时间倒序列出账号私有音色。 |
| `ix_voice_profiles_owner_model` | `(user_id, model_id)` | 多租户维度校验 TTS 模型是否被私有音色引用（v2 替代旧单列索引）。 |
| `ix_threads_owner_pin_activity` | `(user_id, pinned_at DESC NULLS LAST, updated_at DESC)` | 置顶优先排序加载会话侧栏。 |
| `ix_run_attempts_thread_time` | `(thread_id, created_at)` | 查询会话下的尝试。 |
| `ix_run_attempts_running_created` | `(created_at) WHERE status = 'running'` | 巡检/回收长期挂起的运行中尝试。 |
| `ix_run_attempts_finished_at` | `(finished_at) WHERE finished_at IS NOT NULL` | 按完成时间清理或回溯历史运行记录。 |
| `ix_run_attempts_created_status` | `(created_at, status)` | 数据大屏按日统计运行总量与状态分布。 |
| `ix_run_attempts_user_created` | `(user_id, created_at DESC)` | 按用户直接统计运行次数与回溯历史尝试（v2 非部分索引）。 |
| `ix_bases_owner_activity` | `(user_id, updated_at DESC)` | 查询用户知识库及默认配置。 |
| `ix_bases_owner_embedding_model` / `ix_bases_owner_rerank_model` | `(user_id, embedding_model)` / `(user_id, rerank_model)` | 多租户维度校验知识库向量/重排模型引用。 |
| `documents_storage_path_key` | `(storage_path)`，唯一 | 保证一条对象存储路径只对应一份文档。 |
| `ix_documents_base_time` | `(kb_id, created_at DESC)` | 按库列出文档。 |
| `ix_documents_owner_time` | `(user_id, created_at DESC)` | 按用户查找文档。 |
| `ix_documents_owner_kb_ready` | `(user_id, kb_id) WHERE status = 'ready' AND enabled = true` | 检索阶段快速定位范围内可用且已启用文档。 |
| `ix_documents_created_at` | `(created_at)` | 数据大屏按日统计文档上传趋势（v2 新增）。 |
| `ix_ingestion_jobs_doc_history` | `(doc_id, id DESC)` | 读取某份文档的最新任务和历史。 |
| `ix_ingestion_jobs_doc_succeeded` | `(doc_id, id DESC) WHERE status = 'succeeded'` | 回溯文档最近一次成功入库的模型与分块快照。 |
| `ix_ingestion_jobs_finished_at` | `(finished_at) WHERE finished_at IS NOT NULL` | 按完成时间统计入库吞吐与清理历史任务。 |
| `ux_ingestion_jobs_active_doc` | `(doc_id) WHERE status IN ('queued', 'parsing', 'indexing')`，唯一 | 阻止为同一文档重复排队。 |
| `ix_ingestion_jobs_fifo` | `(queued_at, id) WHERE status IN ('queued', 'parsing', 'indexing')` | 根据确认入队顺序领取，崩溃后未结束任务仍可领取。 |
| `ix_ingestion_jobs_lease` | `(lease_until, queued_at, id) WHERE status IN ('queued', 'parsing', 'indexing')` | 仅覆盖活跃任务的部分复合索引，按租约到期与入队顺序高效回收超时任务。 |
| `ix_ingestion_jobs_owner_embedding_history` | `(user_id, embedding_model, id DESC)` | 多租户维度查询历史入库任务对向量模型的引用。 |
| `ux_parent_chunks_doc_index` | `(doc_id, chunk_index)`，唯一 | 保证文档内父块序号唯一并覆盖按 `doc_id` 前缀查询（v2 已移除冗余 `ix_parent_chunks_doc`）。 |
| `ix_platforms_owner_name` | `(user_id, name, id)` | 按账号与名称排序查询平台列表（v2 新增）。 |
| `ix_models_platform` | `(platform_id)` | 按平台级联列出或删除关联模型。 |
| `ix_models_owner_kind_id` | `(user_id, kind, id)` | 按账号与模态快速筛选模型及校验职责绑定。 |
| `ix_models_owner_upstream_lower` | `(user_id, lower(upstream_name))` | 按账号不区分大小写快速检索上游模型。 |
| `ux_models_owner_platform_upstream_lower` | `(user_id, platform_id, lower(upstream_name))`，唯一 | 防止同一用户同一平台下出现仅大小写不同的重复上游模型。 |
| `ix_role_bindings_owner_model` | `(user_id, model_id)` | 多租户维度校验默认职责引用。 |
| `ix_announcements_published_updated` | `(published, updated_at DESC)` | 快速查询已发布且按更新时间倒序的生效公告。 |
| `ux_mail_accounts_endpoint` | `(smtp_host, username, lower(from_email))`，唯一 | 防止发信邮箱池重复录入同一发信账号端点（v2 新增）。 |

### 2.10 模型目录字段

| 表 | 字段 | 类型和作用 |
| --- | --- | --- |
| `model_catalog.platforms` | `id` | `uuid` 主键。 |
| 同上 | `user_id` | `bigint`，平台所属账号。 |
| 同上 | `name` | `text`，平台名称，可区分同一协议的不同网关或账号。 |
| 同上 | `provider` | `text`，匹配请求协议与默认连接。 |
| 同上 | `base_url` | `text`，可空的平台连接覆盖。 |
| 同上 | `api_key_ciphertext` | `bytea`，可空的 Fernet 可逆加密密文，接口面向账号本人解密回显。 |
| 同上 | `updated_at` | `timestamptz`，平台配置最后修改时间。 |
| `model_catalog.models` | `id` | `text` 主键，保存随机 UUID，改名和调换平台后保持原值。 |
| 同上 | `user_id` | `bigint`，模型所属账号。 |
| 同上 | `catalog_id` | `uuid` 唯一键，参与物理向量集合命名。 |
| 同上 | `display_name` | `text`，控制台展示名。 |
| 同上 | `upstream_name` | `text`，实际发给提供商的模型名称。 |
| 同上 | `platform_id` | `uuid` 逻辑外键，与 `user_id` 共同关联平台。确认删除平台时由应用层事务级联清理模型，仍被职责、知识库、入库或音色引用的模型会阻止操作。 |
| 同上 | `kind` | `text`，CHECK 限定对话（`chat`）、向量（`embedding`）、重排（`rerank`）、语音识别（`asr`）、语音合成（`tts`）或视觉（`vision`）。 |
| 同上 | `enabled` | `boolean`，是否进入运行候选。 |
| 同上 | `temperature` | `double precision`，可空的对话温度。 |
| 同上 | `max_tokens` | `integer`，可空的对话最大输出长度。 |
| 同上 | `disable_thinking` | `boolean`，对话适配器禁用思考开关。 |
| 同上 | `dimensions` | `integer`，仅用于向量。修改时分配新的物理索引代际并排队重建。 |
| 同上 | `quota_total` | `bigint`，可空（CHECK `>= 0`），模型初始免费总额度（未配置则不追踪剩余量）。 |
| 同上 | `quota_used` | `bigint`，必填，默认 `0`（CHECK `>= 0`），累计已消耗额度。 |
| 同上 | `quota_unit` | `text`，可空，额度计量单位（如 `tokens`、`chars`、`seconds`）。 |
| 同上 | `quota_reset_policy` | `text`，可空，额度重置策略说明（如一次性免费赠送、按月重置）。 |
| 同上 | `quota_expires_at` | `timestamptz`，可空，免费额度到期时间。 |
| 同上 | `quota_exhausted` | `boolean`，必填，默认 `false`，额度已耗尽或上游 403 `AllocationQuota.FreeTierOnly` 熔断标记。 |
| 同上 | `updated_at` | `timestamptz`，模型最后更新时刻。 |
| `model_catalog.role_bindings` | `user_id`, `role` | 复合主键，每个账号独立绑定应用职责（v2 已移除冗余 `kind` 列，职责与模态映射由应用层 `ROLE_SPECS` 唯一裁决）。 |
| 同上 | `model_id` | `text`，逻辑关联 `model_catalog.models.id`，由应用层校验归属与模态一致。 |
| `model_catalog.revision` | `user_id` | `bigint` 主键，每个账号一行，作为目录读写锁的目标。 |
| 同上 | `version` | `bigint`，配置变化时递增，供各进程刷新缓存。 |

Docker 使用 [01-schema.sql](../deploy/postgres/init/01-schema.sql) 统一建立平台、模型与注册触发器（新账号注册时自动创建 `model_catalog.revision` 记录）。平台、模型和职责绑定从空开始，由账号所有者自行添加。同一账号同一平台下，上游模型名称唯一。知识库的向量和精排、入库任务的向量以及音色的合成模型均由应用层按 `user_id` 校验归属。平台连接和凭证从当前账号的目录读取。

## 3. PostgreSQL 图检查点字段字典

以下三张表由 Docker 的 [检查点初始化脚本](../deploy/postgres/init/02-checkpoint.sql) 创建，`AsyncPostgresSaver` 在运行时读写。主图从 `checkpoint_ns = ''` 进入，LangGraph 为子图维护内部命名空间。表与表之间通过复合键逻辑关联，未定义数据库外键。会话删除用例在持有执行锁时先提交业务删除，再调用 Saver 按会话键清理检查点；若检查点清理暂遇异常，由后台 `cleanup_orphan_checkpoints` 维护任务重试回收。

### 3.1 `checkpoint.checkpoints` — 快照索引与图状态

复合主键为 `(thread_id, checkpoint_ns, checkpoint_id)`。

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `thread_id` | `text` | 主键成员 | 应用会话 UUID 的字符串，用于读写同一会话的整组快照。 |
| `checkpoint_ns` | `text` | 主键成员，默认空字符串 | 区分主图与子图的快照范围。 |
| `checkpoint_id` | `text` | 主键成员 | LangGraph 生成的快照 ID，用于定位具体快照。 |
| `parent_checkpoint_id` | `text` | 可空 | 上一个快照的 ID，用于还原检查点时间线。首个快照可以为空。 |
| `type` | `text` | 可空 | SDK 表结构保留的类型列。当前版本的快照写入 SQL 不填它。 |
| `checkpoint` | `jsonb` | 必填 | 快照本体。包括格式版本 `v`、快照 ID `id`、时间 `ts`、内联值 `channel_values`、通道版本 `channel_versions`、各节点已见版本 `versions_seen` 及更新通道 `updated_channels`。 |
| `metadata` | `jsonb` | 必填，默认 `{}` | SDK 附加信息，例如快照来源 `source`、图迭代步 `step`、父命名空间映射 `parents`。键随 SDK 和快照类型而异。 |

### 3.2 `checkpoint.checkpoint_blobs` — 序列化通道内容

复合主键为 `(thread_id, checkpoint_ns, channel, version)`。快照的 `channel_versions` 指向对应版本的通道内容。字符串、数字、布尔等基本值可内联在 `checkpoints.checkpoint`，消息列表、上下文对象等复杂值由 Saver 序列化。

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `thread_id` | `text` | 主键成员 | 所属会话键。 |
| `checkpoint_ns` | `text` | 主键成员，默认空字符串 | 所属图命名空间。 |
| `channel` | `text` | 主键成员 | 图状态通道的名称，例如 `messages` 或 `run_context`。 |
| `version` | `text` | 主键成员 | 该通道值的版本键，供多个快照引用同一版本。 |
| `type` | `text` | 必填 | SDK 的序列化类型标记，供读取时选择解码方式。 |
| `blob` | `bytea` | 可空 | 通道值的二进制载荷。表结构允许用空载荷表示无值。 |

### 3.3 `checkpoint.checkpoint_writes` — 任务级待写记录

复合主键为 `(thread_id, checkpoint_ns, checkpoint_id, task_id, idx)`。Saver 记录当前快照下任务产生的写入供恢复使用。通道可以是普通状态，也可以是 SDK 的控制通道，例如 `__interrupt__`、`__resume__` 或 `__error__`。

| 字段 | 类型 | 约束和默认值 | 作用 |
| --- | --- | --- | --- |
| `thread_id` | `text` | 主键成员 | 所属会话键。 |
| `checkpoint_ns` | `text` | 主键成员，默认空字符串 | 该任务所在的图命名空间。 |
| `checkpoint_id` | `text` | 主键成员 | 该写入所关联的快照，连同会话键和命名空间定位。 |
| `task_id` | `text` | 主键成员 | 生成该写入的 LangGraph 任务标识。 |
| `idx` | `integer` | 主键成员 | 任务内写入的位置。SDK 给部分控制通道分配保留的负索引。 |
| `channel` | `text` | 必填 | 目标状态通道或控制通道名称。 |
| `type` | `text` | 可空 | 写入载荷的序列化类型标记，由 SDK 处理。 |
| `blob` | `bytea` | 必填 | 序列化后的状态值、中断、恢复数据或其他任务写入。 |
| `task_path` | `text` | 必填，默认空字符串 | SDK 内部的任务路径，辅助还原任务写入的顺序和来源。 |

三张检查点表的复合主键均以 `thread_id` 为最左前缀，已天然支持按会话查找和清理；历史冗余的 3 条 `*_thread_id_idx` 单列索引已在 v2.0 基线（`01-schema.sql` 与 `001_v2_schema_cleanup.sql`）中清理。

### 3.4 项目图状态与持久化载荷

下面这些是项目定义的 LangGraph 状态键，Saver 会按值类型保存于快照或通道二进制数据中。

| 图状态键 | 作用 |
| --- | --- |
| `messages` | LangChain 消息序列，包括用户问题、助手回复、工具调用和工具结果。历史接口经投影过滤内部消息，并把工具、进度和正文交给各自的界面组件。 |
| `response_branch` | 本轮回复分支，取 `chitchat` 或 `normal`，审核修订时回到同一分支。 |
| `suggested_title` | 意图节点为默认标题生成的短标题。应用服务写入会话表后发布 SSE。 |
| `revision_count` | 本轮审核打回重答的次数。 |
| `review_passed` | 审核节点是否已放行最终候选。 |
| `review_comment` | 审核摘要。 |
| `review_feedback_msg_id` | 图内反馈消息 ID，供下一步定位并清除对应反馈。 |
| `run_context` | 本轮配置快照，含挂载范围 `kb_ids`、显式模型覆盖 `models` 和四个对话职责的默认模型 ID `default_models`。HITL 恢复沿用此快照。 |

- **HITL**。未决状态从任务中断记录读取，HTTP 层将它转换成 `interrupt_id`、`kind`、`title`、`description`、`payload`。恢复时以该中断 ID 提交人工决定给 LangGraph。数据库没有单独的 HITL 工单表。
- **执行进度与耗时**。`report_progress` 通过工具调用参数保存在消息历史中。轮次耗时使用用户消息的 `additional_kwargs.turn_started_at`（Unix 秒）和 `turn_duration_ms`（完成后的毫秒数），因此可以覆盖跨 HITL 等待的整轮。运行尝试表只记录单次发送或恢复的开始与结束。实时 SSE 全量事件和逐 token 数据没有独立的回放表。
- **引用快照**。检索工具把 `parent_id`、`kb_id`、`doc_id`、`file_name`、`section_path`、`content` 写入工具消息的 `artifact`。历史通过 `tool_call_id` 把工具结果与发起调用的消息关联。正文的 `#source-<parent_id>` 标记定位本轮来源快照，文档删除或重建索引后仍可展示已保存的摘录。当前父块与引用载荷保存章节路径，未保存 PDF 页码或逐页坐标。

## 4. Milvus 子块集合字段字典

按嵌入模型区分集合。每个集合名采用 `MILVUS_COLLECTION` 的前缀、`_v3_` 和模型行身份派生的哈希后缀。同名模型删除后重建会进入新的向量空间。

| 字段 | Milvus 类型 | 作用 |
| --- | --- | --- |
| `pk` | `INT64`，自动生成主键 | 单个子块的集合内部标识。 |
| `text` | `VARCHAR(65535)` | 子块文本。带章节标题前缀时用于向量化，也由中文分析器分词供 BM25 使用。 |
| `dense` | `FLOAT_VECTOR` | 嵌入模型输出的稠密向量。维度由模型决定，例如仓库默认 `text-embedding-v4` 为 1,024 维。 |
| `sparse` | `SPARSE_FLOAT_VECTOR` | Milvus 内建 BM25 函数从 `text` 自动生成的稀疏表示。 |
| `user_id` | `INT64` | 检索必带的用户范围过滤值。 |
| `kb_id` | `VARCHAR(64)` | 知识库 UUID 字符串，供挂载范围过滤和按库清理向量。 |
| `doc_id` | `VARCHAR(64)` | 文档 UUID 字符串，供按文档清理和重建索引。 |
| `parent_id` | `VARCHAR(64)` | PostgreSQL 父块 UUID 字符串，用于父块聚合、回查正文和构建引用。 |

默认模型创建的集合关闭动态字段。`dense` 使用 `AUTOINDEX / L2`，`sparse` 使用 `AUTOINDEX / BM25`。检索先按用户、库范围和向量模型分组召回。命中后按父块 ID 回到 PostgreSQL 校验归属与文档状态，再融合父块候选并按配置重排。Milvus 的子块 ID 和父块的 PostgreSQL UUID 分属各自系统，不构成数据库外键。

## 5. 写入顺序与数据一致性

### 对话执行

1. 校验 `conversation.threads.user_id`，用会话 UUID 查询最新检查点。当前应用进程用会话级执行门闩协调发送、恢复与删除。
2. 开流时写入 `conversation.run_attempts`。LangGraph 按执行步骤保存快照、消息与任务待写记录。
3. 完成、中断、取消或失败后回写尝试终态。恢复创建新的尝试记录，继续使用原会话的检查点。
4. 读取历史时先校验会话归属，再读取最新快照，必要时合并挂起子图中的消息。

### 文档入库和检索

1. **上传**。保存原文件至 MinIO 业务桶，创建 `uploaded` 记录。LLM 策略建议只读取文件元数据和结构统计，客户端可选择是否在确认时提交分块覆盖。
2. **确认**。把文档 `status = 'processing'` 与独立的 `queued` 任务放进同一次提交。独立 Worker 按 `queued_at, id` 使用 `SKIP LOCKED` 并行领取。每份文档使用独立会话锁与 60 秒租约，每 15 秒续租。提交通知负责及时唤醒，周期性扫描兜底重领。
3. **解析**。长 PDF 在对象存储 `_checkpoints/<doc_id>/`（兼容存量本地 `<doc_id>.ingest/`）写入 `pages.txt`（总页数）、`<start>-<end>.md`（固定宽度的原页区间批次，0 起始、右端不包含）和 `parsed.md`（合并正文）。API 的 `pages_done` 从连续完成区间计算，`pages_total` 读取总页数。两者均是读取时计算的展示字段。
4. **索引**。按入库快照生成父子块，先清除同一文档遗留的向量并批量写入 Milvus，再用一个 PostgreSQL 事务替换父块、写入计数并同时把文档置为 `ready`、任务置为 `succeeded`。两个存储分别提交。Worker 在发布事务内核对模型代际和领取凭证。代际变化时清理该任务的旧集合写入，保留解析检查点并重排。召回以当前就绪且启用的文档过滤结果。
5. **通知与删除**。入库事务通过 `knowledge_ingestion_changed` 发出 PostgreSQL 通知，载荷只有用户 ID。SSE 通知浏览器重新拉取最新快照。文档或库删除先清理 Milvus 向量确认无残留后再提交 PostgreSQL 业务删除，最后清理 MinIO 原文件与解析断点（兼容存量本地目录）。历史引用快照随会话检查点保存。

### 初始化与部署边界

- Docker 在空 PostgreSQL 数据卷首次启动时按文件顺序执行 [初始化 SQL](../deploy/postgres/init)。已有卷启动时保留已部署的表结构。
- API 建立连接并检查所需表是否存在。业务 DDL 和 LangGraph 检查点都由部署层准备。
- PostgreSQL 卷保存应用各 Schema，Milvus 的数据依赖自身、etcd 和 MinIO 的卷；上传原件与解析断点均统一持久化至 MinIO 业务桶，多进程部署时入库 Worker 与上传 API 通过同一 MinIO 实例共享对象存储，无需共享本地磁盘。

## 6. 实现入口

| 内容 | 代码 |
| --- | --- |
| 启动、连接池、检查点初始化 | [bootstrap.py](../backend/app/bootstrap.py)、[database.py](../backend/app/infra/database.py)、[checkpointer.py](../backend/app/infra/checkpointer.py) |
| 共享凭据加密与系统表模型 | [crypto.py](../backend/app/core/crypto.py)、[security.py](../backend/app/core/security.py)、[system_models.py](../backend/app/infra/system_models.py) |
| 会话元数据、执行尝试和历史投影 | [会话仓储](../backend/app/modules/conversations/repository.py)、[执行尝试仓储](../backend/app/modules/runs/repository.py)、[历史投影](../backend/app/modules/runs/engine/history.py) |
| 入库配置、队列与解析检查点 | [配置定义](../backend/app/modules/knowledge/schemas.py)、[业务服务](../backend/app/modules/knowledge/service.py)、[入库 Worker](../backend/app/modules/knowledge/ingestion/worker.py)、[解析检查点](../backend/app/modules/knowledge/ingestion/parse_checkpoint.py) |
| Milvus 字段与检索回表 | [Milvus 封装](../backend/app/infra/milvus.py)、[父块切分](../backend/app/modules/knowledge/ingestion/splitter.py)、[检索仓储](../backend/app/modules/knowledge/retrieval/repository.py) |
| 接口与 SSE 数据契约 | [protocol.md](protocol.md) |


## 7. `system` Schema 字典、Redis 键空间与增量迁移

> 汇总记录 `identity.users.email`、`system` 全量系统表、Redis 热点缓存/限流/续传/统计键空间与编号增量迁移清单，确保文档与 [01-schema.sql](../deploy/postgres/init/01-schema.sql) 及 [migrations/](../deploy/postgres/migrations/README.md) 保持一致。

### 7.1 `identity.users.email` 与 `system` / `infra` 全量表

| 表 / 字段 | 核心字段与约束 | 职责 |
| --- | --- | --- |
| `identity.users.email` | `varchar(255)`，必填，唯一 | 账号绑定邮箱，注册强制校验 6 位 Redis 验证码。 |
| `system.settings` | `key (varchar(80) PK)`、`value (jsonb NOT NULL)`、`updated_at (timestamptz NOT NULL DEFAULT now())`、`updated_by (bigint，逻辑外键 → identity.users.id)` | 全局系统键值对配置（如 `registration_enabled` 默认 `true`、系统提示词与合规规则覆盖项）。 |
| `system.announcements` | `id (uuid PK)`、`title (varchar(120) NOT NULL，CHECK 非空去白)`、`content (text NOT NULL，CHECK 非空去白)`、`level (varchar(16) NOT NULL DEFAULT 'info'，CHECK 限定 info / warning / important)`、`published (boolean NOT NULL DEFAULT false)`、`created_by (bigint，逻辑外键 → identity.users.id)`、`created_at`、`updated_at`；索引 `ix_announcements_published_updated (published, updated_at DESC)` | 控制台维护与工作台顶部展示的系统公告。 |
| `system.mail_accounts` | `id (uuid PK)`、`name`、`smtp_host`、`smtp_port (CHECK 1..65535)`、`use_tls`、`username`、`password_ciphertext (bytea)`、`from_email (CHECK 全小写)`、`from_name`、`enabled`、`priority`、`last_used_at`、`last_error`；唯一索引 `ux_mail_accounts_endpoint` | Fernet 可逆加密存储 SMTP 发信邮箱池，按优先级与最近使用时间调度并自动故障转移。 |
| `system.daily_metrics` | `metric_date (date PK)`、`active_users`、`new_users`、`chat_runs`、`chat_runs_completed`、`chat_runs_failed`、`documents_uploaded`、`mail_sent`、`mail_failed`、`api_requests (bigint)`、`updated_at` | 控制台「数据大屏」日维度长期持久化表，由后台维护任务定时幂等刷盘（v2 已移除未使用的 `extra` 列）。 |
| `system.schema_migrations` | `version (varchar(120) PK)`、`checksum (varchar(64))`、`applied_at` | 记录 `deploy/postgres/migrations/` 已执行迁移版本与 SHA-256 防篡改校验和。 |
| `infra.outbox_events` | `id (uuid PK)`、`event_key (text UNIQUE)`、`routing_key (text)`、`payload (jsonb)`、`status (pending / published / failed)`、`attempts (int)`、`last_error`、`available_at`、`locked_until (timestamptz)`、`published_at`、`created_at`；部分索引 `idx_outbox_pending (available_at) WHERE status = 'pending'` 与历史终态清理索引（按 `published_at` / `created_at` 回收已发布与失败记录） | Transactional Outbox 事务性发件箱：与业务事务原子提交后由 Relay 基于 `locked_until` 租约防重拉取并发布至 RabbitMQ `agent.events`。 |
| `infra.consumed_events` | 复合主键 `(consumer, event_key)`、`status (processing / processed)`、`lease_until (timestamptz)`、`processed_at (timestamptz)`；新增按 `processed_at` 清理历史幂等记录与按 `lease_until` 回收超时占位索引 | `IdempotentEventDispatcher` 多消费者隔离幂等去重表，支持租约占位、崩溃接管与 `resource.cleanup.requested` / `knowledge.ingest.requested` / `chat.compliance.check` 至少一次投递下的精准幂等执行。 |

### 7.2 Redis 键空间总览（均带 `{REDIS_KEY_PREFIX}:` 前缀，故障自动降级）

| 键模式 | 数据结构 / TTL | 用途 |
| --- | --- | --- |
| `session:{sid}` | String / 30s 或 JWT 有效期 | 登录会话状态与撤销快速快照。 |
| `rbac:user_roles:{user_id}`、`rbac:role_perms:{role_code}` | JSON String / 86400s | 两层解耦 RBAC 权限缓存，变更时 $O(1)$ 精准 `DEL`。 |
| `console:mail_accounts`、`console:roles`、`console:permissions`、`console:apis`、`console:announcements` | JSON String / 86400s | 控制台静态/低频列表缓存（邮箱池仅存密文字节，不落明文），写操作精准 `DEL`。 |
| `sys:announcements:active`、`sys:setting:{key}` | JSON String / 86400s | 生效公告与系统配置热点缓存。 |
| `bailian:quotas:{platform_id}` | JSON String / 1800s | 百炼模型限流与定价缓存，支持 `force_refresh` 绕过。 |
| `limit:sw:{scope}:{digest}` | ZSET / 窗口期 | 原子 Lua 滑动窗口限流（登录、注册、发码、对话、语音、知识库上传）。 |
| `idempotency:{scope}:{actor_id}:{digest}` | JSON String / 60s–300s | `Idempotency-Key` 关键写接口防重与结果回放。 |
| `run:stream:{run_id}`、`run:meta:{run_id}` | Stream + String / 600s | 对话 SSE 断线续传缓冲（`GET /api/chat/runs/{run_id}/events` 按 `Last-Event-ID` 补拉）。 |
| `analytics:dau:{date}`、`analytics:online`、`analytics:daily:{date}` | HLL / ZSET / HASH | 实时日活、5 分钟在线人数与当日业务指标计数，定时刷盘至 `system.daily_metrics`。 |
| `analytics:overview:{days}` | JSON String / 30s | 数据大屏聚合视图短时缓存。 |
| `app:android_release:latest` | JSON String / 30d | 最新 Android 客户端发版元数据持久化兜底，支持服务重启与多实例回源查询。 |
| `app:android_release:updated` | Pub/Sub 通道 | 跨实例广播 Android 新版本发布通知，各 API 副本收到后刷新本地快照并唤醒本进程 SSE 订阅者。 |

### 7.3 数据库演进机制与迁移记录

- **初始化基线**：空库首次启动由 Docker 执行 v2.0 初始化基线 [01-schema.sql](../deploy/postgres/init/01-schema.sql) 与 [02-checkpoint.sql](../deploy/postgres/init/02-checkpoint.sql)。
- **增量迁移**：后续所有改表按编号追加到 [deploy/postgres/migrations/](../deploy/postgres/migrations/README.md)，通过 `python3 scripts/db_migrate.py status` / `up [--dry-run]` 事务执行。已合入迁移清单：

| 迁移脚本 | 变更内容 |
| :--- | :--- |
| `001_v2_schema_cleanup.sql` | **v2.0 冻结基线幂等升级脚本**（历史 `001..007` 已折叠进 `01-schema.sql`）：裁剪死列（`daily_metrics.extra`、`role_bindings.kind`、`documents.{content_sha256,mime_type}`、`parent_chunks.char_count`、`voice_profiles.error_message`）与冗余索引；收紧 `run_attempts.user_id NOT NULL`；修复 `trg_threads_touch_updated_at` / `trg_users_touch_updated_at` / `trg_models_touch_updated_at` 触发器守卫；新增 `ix_platforms_owner_name`、`ix_documents_created_at`、`ix_voice_profiles_owner_model`、`ux_mail_accounts_endpoint` 及邮箱全小写 CHECK 约束。在新库上执行为安全 no-op。 |
| `002_outbox_and_mq.sql` | **RabbitMQ 事务性发件箱与幂等去重表**（幂等建表，遵循零物理外键规范）：创建 `infra` Schema、`infra.outbox_events`（含部分索引 `idx_outbox_pending`）与 `infra.consumed_events`，支撑 `backend/app/infra/mq/` 异步解耦管线。 |
| `003_outbox_and_mq_hardening.sql` | **Outbox 租约锁与多消费者幂等表生产加固**（幂等升级，零物理外键）：为 `infra.outbox_events` 新增 `locked_until` 租约列与终态历史清理索引；将 `infra.consumed_events` 升级为复合主键 `(consumer, event_key)` 并新增 `status`、`lease_until` 及超时/历史清理索引。 |

### 7.4 全库逻辑外键规范（已落地）

- **零物理外键红线**：自 v2.0 基线（`01-schema.sql`）起，全库 6 个业务 Schema（`identity`、`conversation`、`model_catalog`、`knowledge`、`system`、`infra`，连同 `checkpoint` 共 7 个 Schema）与全部 SQLAlchemy ORM 模型均**不声明物理 `FOREIGN KEY` / `REFERENCES` 约束**，上文 ER 图与字段字典中的关联关系均表示**逻辑外键**，并由 `backend/tests/test_db_orm_alignment.py` 自动化门禁守护。
- **应用层事务级联清理**：
  - 删除用户（`ConsoleUsersRepository.delete_user`）：在同一事务内显式撤销会话、清理全部 15 张个人关联子表与关联会话的 LangGraph 检查点表（`checkpoints` / `checkpoint_blobs` / `checkpoint_writes`），并置空 `system.settings.updated_by` 与 `system.announcements.created_by`；开启 RabbitMQ 时同事务写入 `resource.cleanup.requested` Outbox 事件异步清理对应 MinIO 文档/音色对象与 Milvus 向量（关闭时保留提交后同步回退清理）。
  - 删除角色（`ConsoleRepository.delete_role`）：显式清理 `identity.role_permissions` 与 `identity.user_roles`。
  - 过期会话回收（`cleanup_expired_sessions`）：显式清理关联 `identity.refresh_tokens`。
  - 删除会话（`ChatThreadRepository.delete`）：显式清理关联 `conversation.run_attempts`。
  - 删除知识库 / 文档（`KnowledgeRepository.delete_kb` / `delete_document`）：显式清理关联 `knowledge.parent_chunks`、`knowledge.ingestion_jobs` 与 `knowledge.documents`。
- **存量库平滑升级**：执行 `python scripts/db_migrate.py up` 即可幂等执行 `001_v2_schema_cleanup.sql`，无损追平存量库结构（全新 v2.0 空库上执行为安全 no-op）。
