# 项目交接文档（Handoff Guide）

> **更新时间**：2026-11-29  
> **适用对象**：接手本项目的 AI 编码代理或开发者  
> **前置必读**：修改接口、架构或状态流前，请同步阅读 [architecture.md](./architecture.md)、[protocol.md](./protocol.md) 以及双仓库根目录的 `AGENTS.md`。

---

## 1. 项目概览与双仓库定位

本项目是一个从学习验证逐步演进为生产级通用 AI Agent 的全栈工程，由两个同级工作区组成：

| 仓库路径 | 职责 | 核心技术栈 |
| :--- | :--- | :--- |
| `d:\WorkSpace\learn-agent` | 后端与实验仓（架构与接口单一事实来源） | Python 3.13（Conda `learn-agent`）、FastAPI（全异步 + 原生 SSE）、LangChain 1.4 / LangGraph 1.2、SQLAlchemy Async + asyncpg + psycopg、PostgreSQL 16、Milvus 3.0、MinerU SDK |
| `d:\WorkSpace\learn-react` | 前端工作台（多会话、流式输出、HITL、知识库、调试面板） | React 19、TypeScript（`strict`）、Vite 8、Tailwind CSS v4、Radix UI、TanStack Query、Zustand、`react-dropzone`、`react-markdown` + `rehype-highlight`、`motion`、`sonner` |

**协作模式**：用户重点关注后端架构设计、代码规范与全栈功能体验验收，极少手写前端代码；AI 代理需对前后端分层整洁度、严格类型安全及可验收质量负责。

---

## 2. 铁律与用户红线（接手必读，切勿违背）

### 2.1 环境与工具链红线
- **严禁使用 `uv`**（不要引入 `uv` 或生成 `uv.lock`），后端严格使用 **Conda** 环境 `learn-agent`（路径：`C:\Users\Fuck\.conda\envs\learn-agent\`）。
- **严禁擅自覆写或泄露 `.env` 密钥**：`d:\WorkSpace\learn-agent\.env` 包含用户真实的 `DASHSCOPE_API_KEY` 等配置。
- **Windows 兼容性**：`app/main.py` 启动 `uvicorn` 必须保留 `SelectorEventLoop` 配置，否则 `psycopg` 异步连接池在 Windows 下报错。
- **PowerShell 管道编码注意**：在 Windows PowerShell 5.1 中若向 `docker exec -i ... psql` 传入含中文 SQL，不可直接用 `Get-Content -Raw | ...`（可能乱码），应以显式 UTF-8 字节流或容器内文件执行。

### 2.2 分层与代码规范红线
- **后端依赖方向**：`modules (router -> service -> repository) -> (agents, rag, infra) -> core`。
  - `app/agents/` 与 `app/rag/` **严禁**导入 `fastapi` 或 `app/modules/`。
  - `service.py` **严禁**直接持有或调用 `AsyncSessionFactory` / `open_session()`，数据库操作与后台独立短会话一律收敛在 `repository.py`。
  - **禁止**恢复 `app/agents/nodes/` 目录（已清除：提示词统一放 `app/agents/prompts/`，路由/审核放 `app/agents/{router,reviewer}.py`，子工作流放 `app/agents/graphs/workflows.py`）。
  - **禁止**在 `app/main.py` 中散落 `registry.register(...)` 逻辑，`lifespan` 只做一行 `init_agent_registry(checkpointer)` 获取。
- **前端依赖方向**：`app -> features -> (protocol, shared)`。
  - 禁止 `shared` 反向依赖 `features`/`app`；禁止 `features` 间互相直接读写内部 Zustand Store。
  - `src/protocol/` **严禁使用 `any`**，SSE 事件保持 `snake_case` 判别联合类型。
  - 每次修改前端代码后，交付前**必须通过** `npm run lint` 与 `npm run build`（`tsc -b && vite build`）。

### 2.3 API 与协议红线
- 统一 RPC 风格：`/api/<模块>/<动作>`（**无 `/v1`**），**只允许 `GET` 和 `POST`**（禁止 `PUT`/`PATCH`/`DELETE`）。
- 请求/响应 JSON 与 SSE 载荷字段统一 `snake_case`。
- 除 `/health`、`/api/auth/login`、`/api/auth/register` 外全部强制 JWT 鉴权，并校验 `thread_id`/`kb_id`/`doc_id` 归属权。
- 禁止把 LangChain/LangGraph 原始对象透传给前端，所有流事件必须经 `app/modules/chat/translator.py` 防腐层翻译。

### 2.4 架构与模型使用红线
1. **禁止隐式默认模型**：`app/infra/llm/` 中 `get_chat_model(model_name)`、`get_role_model(role)`、`get_embedding_model(model_name)`、`get_role_embedding(role)`、`get_reranker(model_name)`、`get_role_reranker(role)` 均强制显式传参，传空直接抛 `ValueError`。
2. **启动预热与日志可观测**：`app/main.py` 在 `lifespan` 中调用 `init_model_registry(DEFAULT_MODELS_YAML, eager=True)`，启动时预热实例化所有已配置 Chat/Embedding/Rerank 模型并打印结构化日志（已加载列表、跳过列表、Role 映射）。
3. **无独立 `hitl_assistant`**：HITL（`ask_human`）仅作为工具层能力（`app/agents/tools/hitl.py`），由 LLM 自主决定是否调用，不作为独立 Agent 暴露。
4. **全路径强制经过审核层**：主图统一为三层结构，用户选「通用助手（`default`）」走 LLM 意图路由，选专职入口（`task_agent` / `knowledge_agent`）仅跳过路由 LLM 分类直达子工作流，**任何路径都不允许跳过 `review_node`**。
5. **子图 Checkpointer 约束**：主图内嵌的子工作流（`task_agent` / `knowledge_agent` / `chitchat`）必须使用 `checkpointer=None`（继承父图 `AsyncPostgresSaver` 以支持 HITL `interrupt()`，同时避免 `checkpointer=True` 导致 `RemoveMessage` 撤回的草稿被子图复活）。
6. **RAG 解析禁止黑盒降级**：`.md`/`.markdown`/`.txt` 直接读取 UTF-8；`.pdf`/`.doc`/`.docx`/`.ppt`/`.pptx`/图片**严格通过 `mineru-open-sdk`（MinerU）解析** + LLM 标题规整。未配置 `MINERU_TOKEN` 时直接抛出 `400 MINERU_TOKEN_MISSING`，**绝不允许**静默降级到 `pypdf` 等低精度库。

---

## 3. 系统架构与核心代码地图

### 3.1 统一主 Graph 编排（LangGraph）

```mermaid
flowchart LR
    U["用户输入 + RuntimeContext(user_id, agent_id, kb_ids)"] --> R["route_node (IntentRouter)"]
    R -->|"agent_id=task_agent 或路由命中"| T["task_agent (工具 + ask_human)"]
    R -->|"agent_id=knowledge_agent 或路由命中"| K["knowledge_agent (RAG + ask_human)"]
    R -->|"路由命中闲聊"| C["chitchat"]
    R -->|"意图不明"| F["fallback"]
    T --> REV["review_node (OutputReviewer)"]
    K --> REV
    C --> REV
    F --> REV
    REV -->|"通过 / 达到最大修订次数(1)"| END["输出 END"]
    REV -->|"打回：RemoveMessage + 注入修订建议"| R
```

- **RuntimeContext**：`AgentRuntimeContext(user_id, agent_id, kb_ids)`（[state.py](file:///d:/WorkSpace/learn-agent/app/agents/state.py)），在 `ChatService` 调图时通过 `context=` 注入，`search_knowledge_base` 工具通过 `ToolRuntime[AgentRuntimeContext]` 读取当前用户与挂载的 `kb_ids`。
- **审核打回与前端撤回**：`OutputReviewer` 判定草稿不合格时，发射 `RemoveMessage` 撤回原草稿并附加修订建议回流重做；`GraphStreamTranslator` 捕获 `RemoveMessage` 后下发 `message_remove` SSE 事件，前端 `reducer.ts` 同步移除对应气泡。

### 3.2 后端目录地图（`d:\WorkSpace\learn-agent\app`）

| 目录 / 文件 | 核心职责 |
| :--- | :--- |
| `app/main.py` | FastAPI 入口、`lifespan`（初始化模型池、PG、Checkpointer、Milvus、AgentRegistry）、`access_log_middleware`、`ApplicationError` 全局拦截 |
| `app/core/` | `config.py`（分层 `BaseSettings`）、`exceptions.py`、`logging.py`（structlog）、`security.py`（JWT + Argon2） |
| `app/infra/llm/` | `factory.py`（按 provider 构建 Chat/Embedding/Rerank）、`registry.py`（`ModelRegistry` 显式查询与预热）、`rerank.py`（DashScope 原生重排客户端） |
| `app/infra/` | `database.py`（SQLAlchemy 异步引擎）、`checkpointer.py`（`AsyncPostgresSaver`，独立 `agent` Schema）、`milvus.py`（Milvus 3.0 异步封装与 Dense+BM25 集合管理） |
| `app/agents/` | `registry.py`（`init_agent_registry`）、`state.py`、`schemas.py`、`router.py`（`IntentRouter`）、`reviewer.py`（`OutputReviewer`）、`title.py`（自动标题）、`serialization.py`（快照/消息/中断序列化）、`graphs/{orchestrator,workflows}.py`、`prompts/{system,router,reviewer,title}.py`、`tools/{__init__,hitl,knowledge}.py` |
| `app/rag/` | `parsers.py`（MD/TXT 直读 + MinerU SDK + LLM 标题规整）、`splitter.py`（`ParentChildSplitter` Markdown 标题父块 + 递归子块）、`retriever.py`（`HybridParentRetriever` Milvus RRF 混合召回 -> Cross-Encoder Rerank -> PG `enabled=TRUE` 父块回表）、`models.py`、`repository.py`、`exceptions.py` |
| `app/modules/auth/` | 注册、登录、`/api/auth/me`、`get_current_user` 依赖 |
| `app/modules/chat_thread/` | 会话 CRUD、`/messages`（含 `pending_interrupt`）、`/state`（Graph 快照）、Checkpointer 级联清理 |
| `app/modules/chat/` | `/api/chat/stream`、`/api/chat/resume`、会话并发锁（`active_threads`）、中断态冲突校验（`409`）、`GraphStreamTranslator`（`@singledispatchmethod` SSE 防腐层） |
| `app/modules/knowledge/` | 知识库 CRUD、文档上传入库（PG 父块 + Milvus 子块）、文档启停/删除、在线召回预览 `/api/knowledge/retrieve` |
| `app/modules/meta/` | `/api/meta/agents`、`/api/meta/models` |

### 3.3 前端目录地图（`d:\WorkSpace\learn-react\src`）

| 目录 / 文件 | 核心职责 |
| :--- | :--- |
| `src/protocol/` | `api.ts`、`events.ts`（与后端严格对齐的零 `any` 契约） |
| `src/shared/` | `api/{http,sse,token}.ts`（JWT 注入、401 登出、POST-SSE 流解析）、`components/ui/{Badge,Button,Dialog,Input,Select,Switch}.tsx` |
| `src/app/` | `providers.tsx`（含支持 Vite HMR 自动复位的 `AppErrorBoundary`）、`router.tsx`（`/`、`/threads/:threadId`、`/knowledge`、`/login`）、`AppLayout.tsx` |
| `src/features/auth/` | 登录/注册页、Token 持久化与启动校验 |
| `src/features/threads/` | 左侧栏（含「对话 / 知识库」一级工作区切换）、会话列表与增删改 |
| `src/features/chat/` | `ChatView.tsx`、`AgentSelector.tsx`、`KnowledgePicker.tsx`（按会话挂载知识库）、`MarkdownBlock.tsx`、`reducer.ts`（纯函数 SSE 归约，支持 `message_remove`）、`store.ts`、`useChatStream.ts` |
| `src/features/execution/` | `NodeStatusBar.tsx`、`ReasoningBlock.tsx` |
| `src/features/hitl/` | `registry.ts`（`interrupt.kind -> Component`）、`ApprovalCard` / `EditArgsCard` / `UserInputCard` |
| `src/features/knowledge/` | `api.ts`（TanStack Query 真实对接 `/api/knowledge/*`）、`store.ts`（仅持久化 `attachedByThread`）、`KnowledgeWorkspace.tsx`（知识库管理、拖拽上传、策略配置、在线召回测试） |
| `src/features/inspector/` | 可折叠验收调试抽屉（原始 SSE 时间线 + Graph State 快照） |

---

## 4. 基础设施、数据模型与模型配置现状

### 4.1 Docker 基础设施（`d:\WorkSpace\learn-agent\deploy\docker-compose.yml`）
当前 5 个容器均已启动且健康：
- `learn-agent-postgres`（`postgres:16`）：端口 `5432`
- `learn-agent-milvus`（`milvusdb/milvus:v3.0.0`）：gRPC `19530`、监控 `9091`
- `learn-agent-minio`（`minio/minio:RELEASE.2022-10-24T18-35-07Z`）：API `9000`、控制台 `9001`
- `learn-agent-etcd`（`quay.io/coreos/etcd:v3.5.13`）：内部 `2379`
- `learn-agent-attu`（`zilliz/attu:v3.0.0-beta.6`）：Milvus 可视化面板 `http://localhost:3000`

### 4.2 PostgreSQL 双 Schema
- **`biz` Schema**（定义于 [01-init-biz-schema.sql](file:///d:/WorkSpace/learn-agent/deploy/postgres/init/01-init-biz-schema.sql)，已应用到运行中的容器）：
  - `biz.users`
  - `biz.chat_threads`（含 `title_source IN ('default', 'auto', 'user')` 支持原子自动标题）
  - `biz.knowledge_bases`（`config JSONB` 存储分块/检索策略）
  - `biz.knowledge_documents`（索引状态 `processing`/`ready`/`failed`、`enabled` 软开关）
  - `biz.knowledge_parent_chunks`（父语义块原文与 `section_path TEXT[]`）
- **`agent` Schema**：由 `AsyncPostgresSaver.setup()` 自动维护 LangGraph Checkpoints。

### 4.3 模型配置（`d:\WorkSpace\learn-agent\config\models.yaml`）
- **Providers**：`ollama`、`dashscope`（OpenAI 兼容接口）
- **Chat Models**：`qwen3.5:4b`（ollama）、`kimi-k3.1-pro`（dashscope）、`qwen3.7-plus`（dashscope）
- **Embeddings**：`text-embedding-v4`（dashscope，1024d）、`qwen3-embedding:0.6b`（ollama，1024d）
- **Rerankers**：`gte-rerank-v2`（dashscope）
- **Roles**：`default_chat -> kimi-k3.1-pro`、`router -> qwen3.7-plus`、`embedding -> text-embedding-v4`、`rerank -> gte-rerank-v2`

### 4.4 关键环境变量（`d:\WorkSpace\learn-agent\.env`）
- 已配齐：`APP_*`、`DB_*`、`JWT_*`、`DASHSCOPE_API_KEY`、`DASHSCOPE_BASE_URL`、`OLLAMA_BASE_URL`、`MILVUS_HOST`/`MILVUS_PORT`/`MILVUS_COLLECTION`、`KNOWLEDGE_STORAGE_DIR`
- **待用户按需填写**：`MINERU_TOKEN=`（目前留空；未填写时上传 `.md`/`.txt` 完全可用，上传 `.pdf`/Office/图片会按约定返回 `400 MINERU_TOKEN_MISSING`）

---

## 5. 已踩坑与关键技术经验（切勿回退）

1. **DashScope `OpenAIEmbeddings` 参数坑**：调用百炼 `text-embedding-v4` 时必须设置 `check_embedding_ctx_length=False` 且 `chunk_size=10`（见 `app/infra/llm/factory.py`），否则 LangChain 默认用 tiktoken 转成 token ID 整数数组发送，百炼接口报 `400`。
2. **DashScope Rerank 接口路径坑**：`gte-rerank-v2` 在 `/compatible-api/v1/reranks` 返回 `404`，必须走百炼原生地址 `{root}/api/v1/services/rerank/text-rerank/text-rerank`（已封装在 `app/infra/llm/rerank.py`）。
3. **Milvus 3.0 中文 BM25**：`app/infra/milvus.py` 已通过 `BM25BuiltInFunction(analyzer_params={"type": "chinese"})` 启用内置中文分词稀疏向量，与 1024d 稠密向量做 RRF 混合检索；检索条件按 `user_id` + `kb_id` 过滤，回表 PG 时再按 `biz.knowledge_documents.enabled = TRUE` 过滤停用文档。
4. **LLM 调用与路由/审核节点静默标签**：路由/审核等内部 LLM 调用打 `tags=["nostream"]`，由 `GraphStreamTranslator` 过滤避免内部 JSON 泄漏到聊天气泡。
5. **前端 HMR 防御**：`AppErrorBoundary` 已监听 `vite:afterUpdate` 自动复位，所有列表与嵌套字段均做了 `Array.isArray` 与默认空数组兜底。

---

## 6. 常用启动与验收命令

```powershell
# 1. 启动/检查 Docker 基础设施（PostgreSQL + Milvus 3.0 + MinIO + Etcd + Attu）
cd d:\WorkSpace\learn-agent\deploy
docker compose up -d

# 2. 启动后端（端口 8000）
cd d:\WorkSpace\learn-agent
C:\Users\Fuck\.conda\envs\learn-agent\python.exe -m app.main

# 3. 运行后端全量自动化测试（最近一次结果：17 passed）
cd d:\WorkSpace\learn-agent
C:\Users\Fuck\.conda\envs\learn-agent\Scripts\pytest.exe -v

# 4. 启动前端开发服务（端口 5173，已代理 /api -> 127.0.0.1:8000）
cd d:\WorkSpace\learn-react
npm run dev

# 5. 前端交付强制门禁（最近一次结果：0 error / 0 warning）
cd d:\WorkSpace\learn-react
npm run lint
npm run build
```

---

## 7. 当前完成状态与下一步建议路线

### 已完成并验证通过
- [x] JWT 鉴权、会话管理、PostgreSQL 双 Schema 隔离与 Checkpointer 持久化记忆
- [x] 统一主图三层架构（`RouteNode -> 子工作流 -> ReviewNode`），支持审核打回撤回草稿（`message_remove`）
- [x] 模型注册中心显式调用改造、启动预热加载与全链路结构化日志
- [x] `ask_human` 共享 HITL 工具 + 刷新恢复 + 挂起态 `409` 防护
- [x] 全栈生产级 RAG（Milvus 3.0 Dense + 中文 BM25 混合检索 + `gte-rerank-v2` 重排 + PG 父子块 + MinerU 解析通道 + 知识库管理与召回测试 UI + 对话内挂载知识库）
- [x] 后端 `pytest` 17/17 通过，前端 `npm run lint` + `npm run build` 0 报错

### 建议下一步推进项（按优先级）
1. **端到端 RAG 体验验收与优化**：
   - 用户填写 `MINERU_TOKEN` 后实测 PDF/DOCX/图片解析入库链路；
   - 在聊天气泡下方补充「工具调用 / 知识库引用溯源折叠卡片」（目前仅在右侧 `InspectorDrawer` 展示原始 `tool_call`/`tool_result`）；
   - 大文档解析入库改为后台异步任务 + 前端轮询状态（目前 `/api/knowledge/upload` 为同步等待完成）。
2. **模型与检索配置动态化**：
   - 扩展 `/api/meta/models` 返回已加载的 `embeddings` 与 `rerankers` 列表，让前端 `KnowledgeWorkspace.tsx` 下拉选项直接由后端驱动而非静态常量；
   - 切换知识库 `embedding_model` 或分块参数后，提供「重建向量索引」操作。
3. **后续规划演进模块（对应 `AGENTS.md` 预留项）**：
   - 多 Agent 协作与更多专职子工作流；
   - `app/infra/mcp.py` 接入 MCP Server 工具生态；
   - `app/agents/context/` 上下文工程（历史消息压缩/摘要、Token 预算管理）与 `app/agents/skills/` 技能机制。
