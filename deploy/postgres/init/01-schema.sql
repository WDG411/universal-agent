BEGIN;  -- 以单一事务开始准备这一组数据库对象。

-- PostgreSQL 数据卷首次初始化时执行。模型目录和业务表直接使用当前结构。
CREATE SCHEMA identity;  -- 保存账户与认证相关数据。
CREATE SCHEMA conversation;  -- 保存会话业务数据和执行记录。
CREATE SCHEMA knowledge;  -- 保存知识库、文件、入库任务和父块。
CREATE SCHEMA model_catalog;  -- 保存模型目录与默认职责。

CREATE TABLE identity.users (  -- 保存账户、密码哈希、状态与目录管理权限。
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,  -- 本表主键，由类型和用途决定生成方式。
    username varchar(80) NOT NULL UNIQUE,  -- 唯一登录名。
    password_hash varchar(255) NOT NULL,  -- 保存 Argon2 哈希供登录校验。
    -- 管理员可修改全局模型目录，默认关闭。
    is_admin boolean NOT NULL DEFAULT false,  -- 控制全局模型和平台设置的写权限。
    status varchar(30) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),  -- 声明此对象允许的状态，供业务层转换和筛选。
    created_at timestamptz NOT NULL DEFAULT now(),  -- 保留记录创建时刻，默认取数据库时间。
    updated_at timestamptz NOT NULL DEFAULT now()  -- 保留最近修改时刻，用于排序和同步。
);  -- 结束本表定义并应用列和约束。

CREATE TABLE conversation.threads (  -- 保存会话归属、标题及展示排序时间。
    id uuid PRIMARY KEY,  -- 本表主键，由类型和用途决定生成方式。
    user_id bigint NOT NULL REFERENCES identity.users (id) ON DELETE CASCADE,  -- 资源所有者，用于鉴权隔离与按用户查询。
    title varchar(200) NOT NULL DEFAULT '新会话',  -- 前端会话列表显示的标题。
    title_source varchar(20) NOT NULL DEFAULT 'default' CHECK (title_source IN ('default', 'auto', 'user')),  -- 区分默认、自动和手动标题，以保护用户编辑。
    created_at timestamptz NOT NULL DEFAULT now(),  -- 保留记录创建时刻，默认取数据库时间。
    updated_at timestamptz NOT NULL DEFAULT now()  -- 保留最近修改时刻，用于排序和同步。
);  -- 结束本表定义并应用列和约束。
CREATE INDEX ix_threads_owner_activity ON conversation.threads (user_id, updated_at DESC);  -- 加快按所有者及最近活动时间查询列表。

-- 一次发送或恢复对应一个尝试，检查点以会话 UUID 串联。
CREATE TABLE conversation.run_attempts (  -- 记录每次新消息或恢复所对应的图执行尝试。
    id uuid PRIMARY KEY,  -- 本表主键，由类型和用途决定生成方式。
    thread_id uuid NOT NULL REFERENCES conversation.threads (id) ON DELETE CASCADE,  -- 关联会话，在图检查点中使用 UUID 的字符串形式。
    graph_version text NOT NULL,  -- 记录本次执行对应的主图版本。
    operation varchar(16) NOT NULL CHECK (operation IN ('start', 'resume')),  -- 区分新消息和 HITL 恢复请求。
    status varchar(16) NOT NULL CHECK (status IN ('running', 'completed', 'interrupted', 'cancelled', 'error')),  -- 声明此对象允许的状态，供业务层转换和筛选。
    created_at timestamptz NOT NULL DEFAULT now(),  -- 保留记录创建时刻，默认取数据库时间。
    finished_at timestamptz,  -- 记录运行结束时刻，未结束时为空。
    CHECK ((status = 'running') = (finished_at IS NULL))  -- 执行中不应存在结束时间，终态必须记录结束时间。
);  -- 结束本表定义并应用列和约束。
CREATE INDEX ix_run_attempts_thread_time ON conversation.run_attempts (thread_id, created_at);  -- 按 thread_id, created_at 建立查询索引。

-- 一个平台可提供多个模型，连接地址与加密凭证集中维护。
CREATE TABLE model_catalog.platforms (  -- 维护多个模型共用的提供商连接和密文凭证。
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL REFERENCES identity.users (id) ON DELETE CASCADE,
    name text NOT NULL CHECK (length(btrim(name)) > 0),  -- 供用户或管理员辨识此资源的名称。
    provider text NOT NULL CHECK (provider IN ('ollama', 'dashscope', 'openai', 'deepseek')),  -- 限定上游客户端使用的协议适配器。
    base_url text,  -- 自定义上游连接地址，空值由提供商选择默认地址。
    api_key_ciphertext bytea,  -- 保存平台密钥的认证加密密文。
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, id)
);  -- 结束本表定义并应用列和约束。

CREATE TABLE model_catalog.models (  -- 维护上游模型名称、类型、专属参数与索引代际。
    id text PRIMARY KEY DEFAULT gen_random_uuid()::text,
    user_id bigint NOT NULL,
    catalog_id uuid NOT NULL UNIQUE DEFAULT gen_random_uuid(),  -- 稳定区分现有索引代际，变更向量空间时刷新。
    display_name text NOT NULL CHECK (length(display_name) > 0),  -- 用于界面显示的模型名称。
    upstream_name text NOT NULL CHECK (length(btrim(upstream_name)) > 0),  -- 实际随 API 请求发送的模型名称。
    -- 平台和模型必须归同一账号。平台被删除时，模型随之清理。
    platform_id uuid NOT NULL,
    kind text NOT NULL CHECK (kind IN ('chat', 'embedding', 'rerank')),  -- 区分对话、向量或重排模型。
    enabled boolean NOT NULL DEFAULT true,  -- 控制模型能否调用或文档是否参与检索。
    temperature double precision CHECK (temperature BETWEEN 0 AND 2),  -- 可选的生成采样温度，限制在接受范围内。
    max_tokens integer CHECK (max_tokens > 0),  -- 可选的生成 Token 上限，提供时必须为正数。
    disable_thinking boolean NOT NULL DEFAULT false,  -- 要求支持该参数的模型关闭思考输出。
    dimensions integer CHECK (dimensions > 0),  -- 向量输出的空间维度，只适用于向量模型。
    updated_at timestamptz NOT NULL DEFAULT now(),  -- 保留最近修改时刻，用于排序和同步。
    UNIQUE (user_id, id),
    UNIQUE (user_id, id, kind),
    CONSTRAINT models_owner_platform_upstream_key UNIQUE (user_id, platform_id, upstream_name),
    FOREIGN KEY (user_id, platform_id) REFERENCES model_catalog.platforms (user_id, id) ON DELETE CASCADE,
    CHECK ((kind = 'embedding') = (dimensions IS NOT NULL)),  -- 强制只有向量模型声明输出维度。
    CHECK (kind = 'chat' OR (temperature IS NULL AND max_tokens IS NULL AND NOT disable_thinking))  -- 对话参数只能由聊天模型设置。
);  -- 结束本表定义并应用列和约束。

CREATE INDEX ix_models_platform ON model_catalog.models (platform_id);  -- 按 platform_id 建立查询索引。

-- 一种职责最多绑定一个模型。复合外键校验模型类型。
CREATE TABLE model_catalog.role_bindings (  -- 指定每种职责的默认模型，并校验绑定模态。
    user_id bigint NOT NULL REFERENCES identity.users (id) ON DELETE CASCADE,
    role text NOT NULL,
    kind text NOT NULL,  -- 区分对话、向量或重排模型。
    model_id text NOT NULL,  -- 关联该职责绑定的内部模型 ID。
    PRIMARY KEY (user_id, role),
    FOREIGN KEY (user_id, model_id, kind) REFERENCES model_catalog.models (user_id, id, kind) DEFERRABLE INITIALLY DEFERRED
);  -- 结束本表定义并应用列和约束。

-- 一次目录修改和版本递增在同一事务完成，通知的监听者据此跳过旧快照。
CREATE TABLE model_catalog.revision (  -- 记录目录快照版本，串行化同一用户的写操作。
    user_id bigint PRIMARY KEY REFERENCES identity.users (id) ON DELETE CASCADE,
    version bigint NOT NULL DEFAULT 0  -- 保存目录版本或单条图通道的版本。
);  -- 结束本表定义并应用列和约束。

CREATE TABLE knowledge.bases (  -- 保存用户知识库及检索、分块的默认设置。
    id uuid PRIMARY KEY,  -- 本表主键，由类型和用途决定生成方式。
    user_id bigint NOT NULL REFERENCES identity.users (id) ON DELETE CASCADE,  -- 资源所有者，用于鉴权隔离与按用户查询。
    name varchar(120) NOT NULL,  -- 供用户或管理员辨识此资源的名称。
    description varchar(500) NOT NULL DEFAULT '',  -- 知识库的可选用途说明。
    embedding_model text NOT NULL CHECK (length(embedding_model) > 0),  -- 在库或入库任务中指定用于生成索引的模型。
    config jsonb NOT NULL CHECK (jsonb_typeof(config) = 'object'),  -- 保存知识库当前默认配置，根节点须为 JSON 对象。
    created_at timestamptz NOT NULL DEFAULT now(),  -- 保留记录创建时刻，默认取数据库时间。
    updated_at timestamptz NOT NULL DEFAULT now(),  -- 保留最近修改时刻，用于排序和同步。
    -- 供文档组合外键验证知识库 ID 与归属用户始终匹配。
    rerank_model text GENERATED ALWAYS AS (NULLIF(config->>'rerank_model', '')) STORED,
    UNIQUE (id, user_id),
    FOREIGN KEY (user_id, embedding_model) REFERENCES model_catalog.models (user_id, id) DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (user_id, rerank_model) REFERENCES model_catalog.models (user_id, id) DEFERRABLE INITIALLY DEFERRED
);  -- 结束本表定义并应用列和约束。
CREATE INDEX ix_bases_owner_activity ON knowledge.bases (user_id, updated_at DESC);  -- 加快按所有者及最近活动时间查询列表。

CREATE TABLE knowledge.documents (  -- 保存上传源文件的归属、位置及入库结果。
    id uuid PRIMARY KEY,  -- 本表主键，由类型和用途决定生成方式。
    kb_id uuid NOT NULL,  -- 关联文档所属知识库。
    user_id bigint NOT NULL,  -- 资源所有者，用于鉴权隔离与按用户查询。
    file_name varchar(255) NOT NULL,  -- 用户上传时的文件名称。
    file_type varchar(30) NOT NULL,  -- 用于选择文本或 MinerU 解析入口的格式类型。
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),  -- 上传文件的实际大小，单位为字节。
    storage_path text NOT NULL UNIQUE,  -- 唯一定位原文件的磁盘路径。
    enabled boolean NOT NULL DEFAULT true,  -- 控制模型能否调用或文档是否参与检索。
    status varchar(30) NOT NULL DEFAULT 'uploaded' CHECK (status IN ('uploaded', 'processing', 'ready', 'failed')),  -- 声明此对象允许的状态，供业务层转换和筛选。
    parent_chunks integer NOT NULL DEFAULT 0,  -- 可检索时保存已写入数据库的父块数量。
    child_chunks integer NOT NULL DEFAULT 0,  -- 可检索时保存已写入向量索引的子块数量。
    created_at timestamptz NOT NULL DEFAULT now(),  -- 保留记录创建时刻，默认取数据库时间。
    updated_at timestamptz NOT NULL DEFAULT now(),  -- 保留最近修改时刻，用于排序和同步。
    FOREIGN KEY (kb_id, user_id) REFERENCES knowledge.bases (id, user_id) ON DELETE CASCADE,  -- 确保文档和知识库有同一所有者，删除知识库时级联清理文档。
    UNIQUE (id, user_id),
    CHECK (  -- 开始声明状态和切片计数的组合约束。
        (status = 'ready' AND parent_chunks > 0 AND child_chunks > 0)  -- 就绪文档至少有一个父块和子块。
        OR (status <> 'ready' AND parent_chunks = 0 AND child_chunks = 0)  -- 其余文档清零可用切片计数。
    )  -- 结束当前多列约束。
);  -- 结束本表定义并应用列和约束。
CREATE INDEX ix_documents_base_time ON knowledge.documents (kb_id, created_at DESC);  -- 按 kb_id, created_at DESC 建立查询索引。
CREATE INDEX ix_documents_owner_time ON knowledge.documents (user_id, created_at DESC);  -- 按 user_id, created_at DESC 建立查询索引。

-- 每次重试新增一条尝试。部分唯一索引确保一个文档最多有一个活跃任务。
CREATE TABLE knowledge.ingestion_jobs (  -- 保存每次文档入库或重建的持久化队列记录。
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,  -- 本表主键，由类型和用途决定生成方式。
    doc_id uuid NOT NULL,
    user_id bigint NOT NULL,
    FOREIGN KEY (doc_id, user_id) REFERENCES knowledge.documents (id, user_id) ON DELETE CASCADE,
    FOREIGN KEY (user_id, embedding_model) REFERENCES model_catalog.models (user_id, id) DEFERRABLE INITIALLY DEFERRED,
    status varchar(16) NOT NULL DEFAULT 'queued'  -- 声明此对象允许的状态，供业务层转换和筛选。
        CHECK (status IN ('queued', 'parsing', 'indexing', 'succeeded', 'failed')),  -- 限制入库任务状态为 Worker 可消费或已结束的状态。
    chunking jsonb NOT NULL CHECK (jsonb_typeof(chunking) = 'object'),  -- 冻结这次入库使用的分块配置快照。
    -- 只重建向量索引时从既有父块恢复子块，不再执行 OCR。
    reuse_parent_chunks boolean NOT NULL DEFAULT false,  -- 从已保存父块重建向量而跳过原文件解析。
    embedding_model text NOT NULL CHECK (length(embedding_model) > 0),  -- 在库或入库任务中指定用于生成索引的模型。
    error_message varchar(1000),  -- 记录可展示的本次失败原因。
    queued_at timestamptz NOT NULL DEFAULT now(),  -- 保存队列提交时刻，为消费顺序提供排序键。
    started_at timestamptz,  -- 记录任务开始被 Worker 消费的时刻。
    finished_at timestamptz,  -- 记录运行结束时刻，未结束时为空。
    CHECK ((status IN ('succeeded', 'failed')) = (finished_at IS NOT NULL)),  -- 成功或失败状态有结束时间，运行中保持为空。
    CHECK ((status = 'failed') = (error_message IS NOT NULL)),  -- 只有失败任务需要记录错误原因。
    CHECK (status = 'queued' OR started_at IS NOT NULL)  -- 领取或完成任务后必须有开始时间。
);  -- 结束本表定义并应用列和约束。
CREATE INDEX ix_ingestion_jobs_doc_history ON knowledge.ingestion_jobs (doc_id, id DESC);  -- 按 doc_id, id DESC 建立查询索引。
CREATE UNIQUE INDEX ux_ingestion_jobs_active_doc ON knowledge.ingestion_jobs (doc_id)  -- 限制一个文档同时最多存在一条活跃尝试。
    WHERE status IN ('queued', 'parsing', 'indexing');  -- 将索引范围限定为尚未结束的入库任务。
CREATE INDEX ix_ingestion_jobs_fifo ON knowledge.ingestion_jobs (queued_at, id)  -- 支持按队列时间领取最早可运行的任务。
    WHERE status IN ('queued', 'parsing', 'indexing');  -- 将索引范围限定为尚未结束的入库任务。

-- 标题和库归属通过文档回表。此表只拥有文本、章节与所属文档。
CREATE TABLE knowledge.parent_chunks (  -- 保存供引用与重建子向量使用的原文父块。
    id uuid PRIMARY KEY,  -- 本表主键，由类型和用途决定生成方式。
    doc_id uuid NOT NULL REFERENCES knowledge.documents (id) ON DELETE CASCADE,  -- 关联任务或父块所属文档，并随文档级联清理。
    section_path text[] NOT NULL DEFAULT '{}',  -- 父块所在的章节层次，用于检索引用展示。
    content text NOT NULL,  -- 检索和引用使用的父块正文。
    created_at timestamptz NOT NULL DEFAULT now()  -- 保留记录创建时刻，默认取数据库时间。
);  -- 结束本表定义并应用列和约束。
CREATE INDEX ix_parent_chunks_doc ON knowledge.parent_chunks (doc_id);  -- 按 doc_id 建立查询索引。

-- 保护引用模型的删除操作，并加快按模型查找知识库与入库任务。
CREATE INDEX ix_bases_embedding_model ON knowledge.bases (embedding_model);  -- 加快定位引用该向量模型的业务记录。
CREATE INDEX ix_ingestion_jobs_embedding_model ON knowledge.ingestion_jobs (embedding_model);  -- 加快定位引用该向量模型的业务记录。

COMMIT;  -- 确认当前脚本中的表、索引或初始数据。
