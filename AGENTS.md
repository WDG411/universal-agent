# AGENTS.md — `agent-react`（全栈一体化仓库）

本文件用于指导 AI 编码代理在 `agent-react` 仓库中遵循既定架构、工程规范与前后端通信契约。
在修改架构、接口或核心模块前，请先阅读 [docs/architecture.md](./docs/architecture.md) 与 [docs/protocol.md](./docs/protocol.md)。

---

## 1. 仓库布局

```text
agent-react/
├── backend/    # FastAPI + LangChain / LangGraph + PostgreSQL + Milvus 3.0 + RAG
├── frontend/   # React 19 + TypeScript (strict) + Vite 8 + Tailwind CSS + Zustand + TanStack Query
├── deploy/     # Docker Compose 与 PostgreSQL 初始化 SQL
└── docs/       # 架构蓝图（architecture.md）与接口/SSE/HITL 契约（protocol.md）
```

---

## 2. 后端约束（`backend/`）

- **环境管理**：使用 **Conda**（`environment.yml` + `requirements.txt`），**禁止**引入 `uv` 或生成 `uv.lock`。
- **持久化与异步**：使用 Docker PostgreSQL（业务 Schema 为 `identity`、`conversation`、`knowledge`，LangGraph 使用 `checkpoint`）与 Milvus 3.0；全异步 I/O；Windows 下 `uvicorn` 必须保留 `SelectorEventLoop`。
- **分层铁律**：
  1. 模块内部遵循 `router -> service -> repository`。跨模块通过公开用例与类型化能力协作，`infra` 与 `core` 保持业务无关。
  2. 业务表和检查点表由 `deploy/postgres/init/` 随 Docker 新数据卷初始化。注册时平台、模型和职责绑定均为空，由用户配置。后端启动只读检查结构并连接存储。
  3. `modules/runs/engine/` 不导入 FastAPI、HTTP 路由或其他业务模块。运行时依赖由装配层通过上下文注入。
  4. `app/main.py` 负责应用工厂和路由挂载，`app/bootstrap.py` 装配依赖。统一执行图由 `build_main_graph(checkpointer)` 构建。
- **模型与编排约束**：
  - `app/infra/llm/` 获取模型必须显式传参，禁止隐式默认模型；启动期预热加载并输出结构化日志。
  - 统一主图 `START → route_node → [chitchat | normal] → review_node → END`。意图节点同时拟定首轮标题。闲聊不绑定工具，正常绑定完整工具集。主图统一持久化，两条分支用 `checkpointer=None`。
  - `ask_human` 作为共享工具由模型自主调用，不设独立 `hitl_assistant`。
  - 富版式文档（PDF / Office / 图片）严格使用 `mineru-open-sdk` 解析，未配置 `MINERU_TOKEN` 时明确报错，禁止黑盒静默降级。
- **防腐层（ACL）**：严禁向前端透传 LangChain / LangGraph 原始对象。`runs/engine/stream.py` 产生标准执行事件，`runs/router.py` 编码为 SSE。

---

## 3. 前端约束（`frontend/`）

- **分层铁律**：
  1. 依赖方向：`app -> features -> (protocol, shared)`。
  2. 禁止 `shared` 反向依赖 `features` 或 `app`；禁止 `features` 之间直接互相读写内部 Zustand store。
- **状态与通信**：
  - 服务端持久数据走 TanStack Query；实时流态与中断态走 Zustand，并由 `features/conversations/runtime/reducer.ts` 纯函数归约。
  - `src/protocol/` **严禁使用 `any`**，字段与后端保持 `snake_case`。
  - POST-SSE 统一通过 `shared/api/sse.ts`（`fetch + ReadableStream + AbortController`）解析；401 自动清理登录态并跳转登录。
- 平台、模型、知识库等**导航项和页签**不得在标签后附加装饰性的数字徽标。业务数量在列表、表格或正文中按需展示。
- 普通操作的成功反馈使用自动消失的 Sonner 提示，短提示末尾省略句号。页面内常驻信息仅用于需要处理的问题或有持续意义的状态。平台列表省略「默认认证」「已保存 API Key」，仅提示缺少凭证。
- 模型与平台目录的表格正文只显示记录或空结果。类型、平台、提供商等分类通过列头筛选。搜索和筛选覆盖完整目录，分页显示当前记录范围。数据区在可用高度内滚动，表头和分页保持可见。
- **交付门禁**：每次修改前端代码后，必须确保以下两项全部通过：
  1. `npm run lint`（ESLint 无报错）
  2. `npm run build`（`tsc -b && vite build` 无报错）

---

## 4. 前后端通信契约铁律

- **RPC 风格**：所有接口统一 `/api/<模块>/<动作>`（**无 `/v1`**），**仅允许 `GET` 和 `POST`**，禁止 `PUT` / `PATCH` / `DELETE`。
- **鉴权与归属校验**：业务接口强制 JWT，注册、登录和健康检查公开，刷新与登出使用受保护的会话 Cookie，涉及 `thread_id` / `kb_id` / `doc_id` 的操作必须校验归属权。
- **契约同步**：修改接口或 SSE 事件时，按 `docs/protocol.md` → `backend/app/modules/*/schemas.py` → `frontend/src/protocol/` 顺序同步更新。

## Agent skills

### Issue tracker

读取、创建或更新工单时，见 [Gitee Issues 工作流](docs/agents/issue-tracker.md)。

### Triage labels

分类或更新工单的分流状态时，见 [分流标签](docs/agents/triage-labels.md)。

### Domain docs

查阅领域术语或架构决策时，见 [单一领域文档布局](docs/agents/domain.md)。
