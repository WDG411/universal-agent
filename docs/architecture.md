# 通用 Agent 项目架构与工程规范

> 本文档为 `learn-agent`（后端）与 `learn-react`（前端）共同遵循的架构蓝图与工程规范。
> 处于渐进学习与验收阶段，但所有正式代码均按生产级通用 Agent 架构落位，不做一次性 Demo 代码堆砌。

---

## 1. 仓库定位与协同关系

| 目录路径 | 角色 | 技术栈主线 |
| :--- | :--- | :--- |
| `backend/` | 后端服务 + 原理实验区 | Python（Conda）+ FastAPI + LangChain / LangGraph + PostgreSQL + Milvus 3.0 |
| `frontend/` | 前端应用（用户侧验收为主） | React 19 + TypeScript（strict）+ Vite 8 + Tailwind CSS + Radix UI + Zustand + TanStack Query + React Router |
| `deploy/` | 容器化基础设施编排 | Docker Compose（PostgreSQL 16 + Milvus 3.0 + MinIO + Etcd + Attu） |

**核心边界**：
- `docs/protocol.md` 是前后端通信契约的**单一事实来源**。
- `backend/notebook/` 仅做独立实验与原理验证，可单向 `import app.*` 复用配置/模型/图，但 `backend/app/` **严禁**反向依赖 `notebook/`。
- 标有 `[预留]` 的目录先在架构上明确归属，学到对应阶段再按需建文件，避免提前堆砌空文件。

---

## 2. 后端架构（`learn-agent`）

采用 **模块化单体 + 领域分离** 架构，兼顾开发效率与演进清晰度。

### 2.1 目录结构

```text
learn-agent/
├── deploy/                              # 与生产一致的容器化基础设施
│   ├── docker-compose.yml               # 当前启动 PostgreSQL，后续按需扩展 Milvus / Redis
│   └── postgres/
│       └── init/
│           ├── 01-init-biz-schema.sql   # 业务 Schema（用户、会话、审计记录等）
│           └── 02-init-agent-schema.sql # Agent / Checkpointer 独立 Schema
│
├── app/
│   ├── main.py                          # FastAPI 入口、lifespan（DB / Checkpointer / Agent 装配与释放）
│   ├── core/                            # 内核层：全局配置与基础能力（零业务依赖）
│   │   ├── config.py                    # Pydantic Settings（数据库、JWT、模型、日志、运行参数）
│   │   ├── exceptions.py                # ApplicationError 统一异常体系与错误码
│   │   ├── logging.py                   # 结构化日志配置（structlog）
│   │   └── security.py                  # JWT 签发/校验 + pwdlib[argon2] 密码哈希
│   │
│   ├── common/                          # 跨模块公共基类模型、分页与通用 Schema
│   │
│   ├── infra/                           # 外部基础设施与连接生命周期管理
│   │   ├── database.py                  # Async SQLAlchemy + PostgreSQL 连接池
│   │   ├── checkpointer.py              # AsyncPostgresSaver 生命周期封装
│   │   ├── milvus.py                    # Milvus 3.0 子向量库封装（Dense + 中文 BM25）
│   │   ├── llm/                         # Chat / Embedding / Rerank 模型工厂与注册中心
│   │   └── mcp.py                       # [预留] MCP Client 连接与外部工具加载
│   │
│   ├── modules/                         # 业务模块（内聚 router / service / repository / models / schemas / exceptions）
│   │   ├── auth/                        # 用户注册、登录、当前用户、JWT 鉴权依赖（deps.py）
│   │   ├── chat_thread/                 # 会话列表、创建、重命名、删除、历史消息与 State 查询
│   │   ├── chat/                        # 对话执行（SSE）、HITL 恢复（Resume）、事件流翻译器
│   │   ├── knowledge/                   # 知识库集合管理、文档上传入库、启停控制与召回预览
│   │   └── meta/                        # 可用 Agent 与已加载模型元数据查询
│   │
│   ├── agents/                          # 通用 Agent 编排核心（纯 LangGraph 领域逻辑，不依赖 FastAPI）
│   │   ├── registry.py                  # Agent 注册与 init_agent_registry 统一装配入口
│   │   ├── state.py                     # AgentRuntimeContext 与主图共享 AgentState
│   │   ├── schemas.py                   # 路由决策、审核结论、标题输出与 HITL 领域模型
│   │   ├── serialization.py             # LangGraph 快照 / 消息 / Interrupt 统一解析与安全序列化
│   │   ├── title.py                     # 首轮意图识别与会话标题生成（显式使用 roles.router）
│   │   ├── prompts/                     # 提示词模板管理（路由、审核、各子工作流提示词、标题生成）
│   │   ├── tools/                       # 工具层（ask_human、时间计算、知识库检索等共享工具）
│   │   ├── graphs/                      # 主图（orchestrator.py）与子工作流层（workflows.py）
│   │   ├── context/                     # [预留] 上下文工程（消息裁剪、摘要、记忆注入）
│   │   └── skills/                      # [预留] Skill 规范与按需加载器
│   │
│   └── rag/                             # 独立知识检索子系统（MinerU 解析 / 父子切分 / 混合检索）
│
├── notebook/                            # 学习实验区（与 app/ 解耦）
├── scripts/                             # 离线与运维脚本
├── tests/                               # 自动化测试（unit / integration）
├── docs/                                # 架构与协议文档
│   ├── architecture.md
│   └── protocol.md
├── environment.yml                      # Conda 环境定义
├── requirements.txt                     # Conda 环境内的 Python 依赖清单
├── AGENTS.md                            # AI 编码代理规范
├── .env.example
└── .gitignore
```

### 2.2 后端架构铁律
1. **单向依赖**：`modules (router -> service -> repository) -> (agents, infra) -> core`。
   - `agents/` 严禁导入 `fastapi` 或 `modules/`，保证可在单测与 Notebook 中独立运行。
   - `router.py` 只负责参数校验、鉴权依赖注入和调用 `service`，不写业务逻辑。
2. **双持久化分离**：
   - 业务数据（用户、会话列表、标题、权限归属、审批记录）走 `infra/database.py` + `modules/*/repository.py`（PostgreSQL 业务 Schema）；
   - 执行态快照（LangGraph 节点记忆、HITL 挂起态、Time Travel）走 `infra/checkpointer.py`（PostgreSQL Agent Schema）。
   - 知识库入库队列存于 PostgreSQL 业务表，应用进程内的后台 worker 使用 PostgreSQL advisory lock 串行消费。PDF 已完成批次保存在原文件旁，重试或重启后从下一个未完成批次继续。运行多个后端进程时，它们需要访问同一份文档存储。
3. **防腐层隔离（ACL）**：LangChain/LangGraph 内部消息对象与事件块不得直接暴露给前端，必须经 `modules/chat/` 中的事件翻译器映射为 `docs/protocol.md` 定义的标准 SSE 事件。
   - 通用任务和资料问答工作流共用工具集。模型判断是否检索，检索范围由当轮挂载的知识库决定。
   - 召回测试和 Agent 使用同一个 `HybridParentRetriever`。多查询模式保留原问题，再并发召回最多两条术语改写或子问题。先按父块去重并过滤停用、未就绪或越界候选，再按倒数排名融合（RRF），最后用原问题对候选子块精排。查询扩展或精排失败时继续使用已有召回结果。
   - 查询转换和融合检索的设计参考 Nir Diamant 的 [RAG_Techniques](https://github.com/NirDiamant/RAG_Techniques)。实现接入本项目现有的 Milvus、PostgreSQL 与模型角色，查询策略存于知识库 JSON 配置，启用时沿用既有索引和引用 ID。
   - 首轮标题独立生成，持久化后通过对话 SSE 通知前端。对话入口、知识库挂载和各职责的模型覆盖值写入图状态，供 HITL 恢复沿用。模型目录由服务端注册表生成，对话模型在请求中绑定，图在启动时编译。
   - 不同向量模型使用独立 Milvus 集合，同一模型下仍按用户和知识库隔离。旧集合沿用 `config/models.yaml` 的 `legacy_embedding` 绑定，迁移自定义部署时应填写旧集合实际使用的模型。多集合检索按排名融合父块，保留引用 ID。
4. **环境与运行时约定**：
   - 使用 **Conda** 管理 Python 环境，不使用 `uv`。
   - 全链路异步 I/O；Windows 下 `uvicorn` 显式配置 `SelectorEventLoop`（兼容 `psycopg` 异步连接池）。
   - 本地固定监听 `127.0.0.1:8000`。

---

## 3. 前端架构（`learn-react`）

采用主流 **Feature-Based 分层架构**，将通用底座、协议契约与业务特性彻底解耦，并内建可一键折叠的调试验收抽屉。

### 3.1 目录结构

```text
learn-react/
├── src/
│   ├── main.tsx                     # 入口挂载
│   │
│   ├── app/                         # 应用壳层（装配、Provider、路由与布局）
│   │   ├── App.tsx
│   │   ├── providers.tsx            # QueryClientProvider / ErrorBoundary / Theme
│   │   ├── router.tsx               # 路由表（登录、会话页、预留配置/知识库页）
│   │   └── AppLayout.tsx            # 三栏壳子：会话侧边栏 + 主对话区 + 可折叠右侧验收抽屉
│   │
│   ├── protocol/                    # 与后端 schemas 严格对齐的通信契约（前端唯一协议源）
│   │   ├── api.ts                   # REST/RPC 请求响应类型（Auth / Thread / Chat / Meta）
│   │   └── events.ts                # SSE 事件判别联合类型 + HITL Interrupt / Decision 类型
│   │
│   ├── shared/                      # 业务无关通用基础设施
│   │   ├── api/
│   │   │   ├── http.ts              # 统一 fetch 客户端（仅 get / post，自动注入 JWT，处理 401）
│   │   │   └── sse.ts               # POST-SSE 解析器（ReadableStream + 分包缓冲 + AbortController）
│   │   ├── components/ui/           # shadcn/ui 无业务基础组件
│   │   ├── lib/                     # 纯工具函数（cn、时间、安全 JSON 解析）
│   │   └── config/                  # 前端环境变量与特性开关
│   │
│   ├── features/                    # 业务特性层（高内聚模块化）
│   │   ├── auth/                    # 登录、注册、Token 持久化、路由守卫与 401 登出
│   │   ├── threads/                 # 会话管理（列表、新建、重命名、删除，基于 TanStack Query）
│   │   ├── chat/                    # 对话与流式状态机
│   │   │   ├── store.ts             # Zustand 运行态（按 threadId 隔离流态、消息块、AbortController）
│   │   │   ├── reducer.ts           # 纯函数：将单条 SSE Event 归约为 UI MessageBlock[]
│   │   │   ├── hooks/               # useChatStream（发送、取消、HITL 恢复接续流）
│   │   │   └── components/          # ChatView、MessageList、MarkdownBlock、Composer、ModelSelector
│   │   ├── execution/               # Agent 执行过程可视化（ReasoningBlock、ToolCallCard、NodeStatusBar）
│   │   ├── hitl/                    # HITL 交互特性
│   │   │   ├── registry.ts          # interrupt.kind -> 交互卡片组件注册表（开闭原则）
│   │   │   └── components/          # ApprovalCard、EditArgsCard、UserInputCard
│   │   └── inspector/               # 可折叠的验收/调试面板（原始 SSE 事件流 + Graph State 快照）
│   │
│   └── styles/
│       └── globals.css              # Tailwind 入口与主题 CSS 变量
│
├── AGENTS.md                        # 前端 AI 编码代理规范
├── vite.config.ts                   # @ 路径别名 + /api -> http://127.0.0.1:8000 代理
├── tsconfig.app.json                # strict 模式 + @/* paths 映射
└── package.json
```

### 3.2 前端架构铁律
1. **单向依赖**：`app -> features -> (protocol, shared)`。禁止 `shared` 依赖业务，禁止 `features` 之间直接侵入读写彼此内部 store。
2. **状态职责分离**：服务端持久数据（会话列表、历史消息、元数据）统一走 TanStack Query；实时流式分片、运行态、HITL 挂起态与中止句柄走 Zustand。
3. **纯函数事件归约**：所有 SSE 事件必须经 `features/chat/reducer.ts` 纯函数归约，禁止在组件 `useEffect` 中散落流式拼接逻辑。
4. **交付门禁**：每次改动完成后，必须通过 `npm run lint` 与 `npm run build`（含 `tsc -b`）。

---

## 4. 演进与扩展路线图

按阶段逐步将能力落位到既定目录，不破坏既有分层：
1. **Phase 1（底座）**：Docker PostgreSQL、核心配置/日志/异常、JWT 鉴权、会话 CRUD、基础流式对话与前端工作台。
2. **Phase 2（工具与记忆）**：Tool Calling、流式思考与工具调用可视化、PostgreSQL Checkpointer 持久化。
3. **Phase 3（HITL 闭环）**：LangGraph `interrupt()` + `/api/chat/resume` + 刷新恢复中断态 + 前端 HITL 注册表卡片。
4. **Phase 4（通用化扩展）**：多模型切换（`infra/llm.py`）、多 Agent / 子图（`agents/graphs/`）、MCP（`infra/mcp.py`）、RAG（`app/rag/`）、上下文工程与 Skills（`agents/context/`、`agents/skills/`）。
