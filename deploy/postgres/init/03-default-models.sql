-- 空库初始化默认平台、模型与职责。真实密钥由管理员保存，或由服务端环境提供。
BEGIN;  -- 以单一事务开始准备这一组数据库对象。

INSERT INTO model_catalog.platforms (name, provider) VALUES ('Ollama', 'ollama'), ('DashScope', 'dashscope');  -- 初始化本地 Ollama 与 DashScope 的共享平台记录。

INSERT INTO model_catalog.models (id, upstream_name, display_name, platform_id, kind, dimensions)  -- 声明初始化模型写入数据库的字段。
SELECT defaults.id, defaults.id, defaults.display_name, platforms.id, defaults.kind, defaults.dimensions FROM (VALUES  -- 从默认清单选取模型参数并关联平台。
    ('qwen3.5:4b', 'Qwen 3.5 4B', 'ollama', 'chat', NULL),  -- 登记可在 Ollama 运行的默认聊天模型。
    ('kimi-k3.1-pro', 'Kimi K3.1 Pro', 'dashscope', 'chat', NULL),  -- 登记与 DashScope 平台共享连接的聊天模型。
    ('qwen3.7-plus', 'Qwen 3.7 Plus', 'dashscope', 'chat', NULL),  -- 登记默认使用的结构化意图和审核模型。
    ('text-embedding-v4', 'Text Embedding v4', 'dashscope', 'embedding', 1024),  -- 登记 DashScope 的 1024 维向量模型。
    ('qwen3-embedding:0.6b', 'Qwen 3 Embedding 0.6B', 'ollama', 'embedding', 1024),  -- 登记 Ollama 的 1024 维向量模型。
    ('gte-rerank-v2', 'GTE Rerank v2', 'dashscope', 'rerank', NULL)  -- 登记 DashScope 的语义重排模型。
) AS defaults(id, display_name, provider, kind, dimensions)  -- 为默认模型的各项数据指定列名。
JOIN model_catalog.platforms AS platforms ON platforms.provider = defaults.provider;  -- 使用初始化平台的主键关联各模型。

INSERT INTO model_catalog.role_bindings (role, kind, model_id) VALUES  -- 为各图节点和知识库能力绑定默认模型。
    -- 主图四个模型职责。意图模型在首轮同时拟定标题。
    ('router', 'chat', 'qwen3.7-plus'),  -- 将意图识别和首轮标题绑定到默认结构化聊天模型。
    ('chitchat', 'chat', 'kimi-k3.1-pro'),  -- 指定无工具闲聊的默认模型。
    ('normal', 'chat', 'kimi-k3.1-pro'),  -- 指定绑定完整工具集的正常回复模型。
    ('reviewer', 'chat', 'qwen3.7-plus'),  -- 指定候选回复的默认审核模型。
    -- 知识库的查询、入库和检索模型单独配置。
    ('query_expansion', 'chat', 'qwen3.7-plus'),  -- 指定为多查询检索补充改写的模型。
    ('chunking_advisor', 'chat', 'qwen3.7-plus'),  -- 指定根据文档统计信息建议分块策略的模型。
    ('embedding', 'embedding', 'text-embedding-v4'),  -- 指定新知识库默认使用的向量模型。
    ('rerank', 'rerank', 'gte-rerank-v2');  -- 指定启用重排时可采用的默认重排模型。

COMMIT;  -- 确认当前脚本中的表、索引或初始数据。
