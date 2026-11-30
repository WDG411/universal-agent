# AGENTS.md — `learn-agent`（后端与实验仓）

本文件用于指导 AI 编码代理在 `d:\WorkSpace\learn-agent` 中遵循既定架构、工程规范与前后端契约。
在修改架构、接口或核心模块前，请先阅读 [docs/architecture.md](./docs/architecture.md) 与 [docs/protocol.md](./docs/protocol.md)。

---

## 1. 项目上下文

- **定位**：从学习验证逐步演进为生产级通用 Agent 的后端工程（FastAPI + LangChain / LangGraph + PostgreSQL）。
- **配套前端仓库**：`d:\WorkSpace\learn-react`（用户主要负责前端验收与后端学习实践）。
- **核心演进目标**：基础工具调用 → 流式输出 → PostgreSQL 持久化记忆 → HITL（中断与恢复）→ 后续扩展多模型切换、多 Agent / 子图、MCP、RAG、上下文工程与 Skills。

---

## 2. 环境与技术栈硬约束

- **Python 环境管理**：使用 **Conda**（`environment.yml` + `requirements.txt`），**禁止**引入 `uv` 或生成 `uv.lock`。
- **持久化**：使用 **Docker PostgreSQL**（`deploy/docker-compose.yml`），保持与生产一致；业务表与 LangGraph Checkpointer 通过独立 Schema 隔离。
- **Web 与流式**：使用 FastAPI 全异步接口，SSE 统一使用 FastAPI 原生 `EventSourceResponse` + `ServerSentEvent`。
- **Windows 兼容**：`uvicorn` 启动必须保留 `SelectorEventLoop` 配置，避免 `psycopg` 异步连接池在 Windows 下报错。
- **鉴权**：统一使用 **JWT**（`pyjwt` + `pwdlib[argon2]`）。

---

## 3. 目录与分层铁律

主包位于根目录 `app/`（不套 `src/`）：
- `app/core/`：配置（`config.py`）、异常（`exceptions.py`）、日志（`logging.py`）、安全与 JWT（`security.py`）。零业务依赖。
- `app/common/`：跨模块公共基类与通用 Schema。
- `app/infra/`：外部基础设施（`database.py`、`checkpointer.py`、`llm.py`，预留 `mcp.py`）。
- `app/modules/<domain>/`：模块化单体业务域（`auth`、`chat_thread`、`chat`，预留 `meta`），每个模块内聚 `router.py` / `service.py` / `repository.py` / `models.py` / `schemas.py` / `exceptions.py`。
- `app/agents/`：纯 LangGraph 编排领域层（`registry.py`、`state.py`、`schemas.py`、`prompts/`、`tools/`、`nodes/`、`graphs/`，预留 `context/`、`skills/`）。
- `app/rag/`：`[预留]` 独立检索子系统。
- `notebook/`：学习实验目录。

**强制依赖方向**：
1. `modules (router -> service -> repository) -> (agents, infra) -> core`
2. `app/agents/` **严禁**导入 `fastapi` 或 `app/modules/`。
3. `app/` **严禁**导入 `notebook/`；`notebook/` 允许单向导入 `app.*` 做交互实验。
4. 禁止在 `app/` 下堆砌一次性教学编号文件（如 `g01_*.py`、`lesson02.py`）；所有工程代码按职责归位。
5. 标记 `[预留]` 的目录在未实现对应阶段功能前**不要**提前创建空文件。

---

## 4. 接口、SSE 与 HITL 规范

- **路由风格**：统一 `/api/<模块>/<动作>`，**不要 `/v1`**；**只允许 `GET` 与 `POST`**，禁止使用 `PUT` / `PATCH` / `DELETE`。
- **命名风格**：所有 API JSON 与 SSE 载荷统一 `snake_case`。
- **对话与恢复拆分**：新对话走 `POST /api/chat/stream`，HITL 恢复走 `POST /api/chat/resume`。
- **权限校验**：除登录/注册/健康检查外，所有接口必须校验 JWT，且涉及 `thread_id` 的操作必须校验归属权。
- **防腐层（ACL）**：严禁将 LangChain/LangGraph 原始消息或事件对象直接返回给前端，必须翻译为 `docs/protocol.md` 约定的标准 SSE 事件（每条携带 `run_id`）。
- **HITL 一致性**：
  - `GET /api/chat-thread/messages` 必须同时返回未决 `pending_interrupt` 以支持刷新恢复。
  - 会话处于中断挂起态时，拒绝直接调用 `/api/chat/stream` 并返回 `409 Conflict`。
- **契约同步**：修改接口或事件字段时，必须同步更新 `docs/protocol.md`、`app/modules/*/schemas.py` 以及配套前端 `d:\WorkSpace\learn-react\src\protocol\`。

---

## 5. 开发与验证习惯

- 保持变更聚焦，遵循渐进式落地原则，避免过度抽象。
- 涉及数据库 Schema 变更时，同步维护 `deploy/postgres/init/` 初始化脚本。
- 新增工具、状态归约、事件翻译或 HITL 逻辑时，在 `tests/` 中补充对应单测或集成测试。
