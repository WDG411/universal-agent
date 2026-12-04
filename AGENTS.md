# AGENTS.md — `agent-react`（Universal Agent 全栈一体化仓库）

本文件用于指导任意 AI 编码代理（不依赖特定账号记忆或个人技能）在 `agent-react` 仓库中遵循既定架构、工程规范、UI 规范与 Gitee MCP 发版流程。
在修改架构、接口或核心模块前，请先阅读 [docs/architecture.md](./docs/architecture.md) 与 [docs/protocol.md](./docs/protocol.md)。

---

## 1. 仓库布局

```text
agent-react/
├── backend/    # FastAPI + LangChain / LangGraph + PostgreSQL + Milvus 3.0 + Redis + RAG + 语音 + RBAC + 邮箱池
├── frontend/   # React 19 + TypeScript (strict) + Vite 8 + Tailwind CSS v4 + Zustand + TanStack Query/Table
├── deploy/     # Docker Compose（Postgres 容器 learn-agent-postgres / 库与用户 learn_agent）与初始化 SQL
├── docs/       # 架构蓝图（architecture.md）、数据库字典（database.md）、契约（protocol.md）与代理规范（agents/）
└── scripts/    # 跨账号复用的 Gitee MCP 自动化脚本（gitee_mcp.py，零硬编码密钥）
```

---

## 2. 后端约束（`backend/`）

- **环境管理**：使用 **Conda**（`environment.yml` + `requirements.txt`），**禁止**引入 `uv` 或生成 `uv.lock`。
- **持久化与异步**：使用 Docker PostgreSQL（业务 Schema 为 `identity`、`conversation`、`knowledge`、`model_catalog`、`system`，LangGraph 使用 `checkpoint`）、Milvus 3.0 与 Redis；全异步 I/O；Windows 下 `uvicorn` 与 Worker 必须保留 `SelectorEventLoop`。
- **RBAC 与系统治理**：
  - `identity` 下维护标准 RBAC 四表（`roles`、`permissions`、`role_permissions`、`user_roles`），每名用户单一主角色，后端接口统一通过 `Depends(require_permission("..."))` 实时查库鉴权。
  - `identity.users.email` 为必填唯一字段，注册强制校验 6 位 Redis 邮箱验证码。
  - 系统级治理表统一放在独立 `system` schema 下（`system.settings`、`system.announcements`、`system.mail_accounts`）；SMTP 发信凭据使用 Fernet 加密存库，不走 `.env` 明文配置。
- **分层铁律**：
  1. 模块内部遵循 `router -> service -> repository`。跨模块通过公开用例与类型化能力协作，`infra` 与 `core` 保持业务无关。
  2. 业务表和检查点表由 `deploy/postgres/init/` 随 Docker 新数据卷初始化。后端启动只读检查结构并连接存储。
  3. `modules/runs/engine/` 不导入 FastAPI、HTTP 路由或其他业务模块。运行时依赖由装配层通过上下文注入。
  4. `app/main.py` 负责应用工厂和路由挂载，`app/bootstrap.py` 装配依赖，`app/worker.py` 为独立入库 Worker 入口。统一执行图由 `build_main_graph(checkpointer)` 构建。
- **模型、凭证与编排约束**：
  - `app/infra/llm/` 获取模型必须显式传参，禁止隐式默认模型；启动期预热加载并输出结构化日志。
  - **严格多租户凭证隔离**：服务端禁止提供云端模型 API Key 或 `MINERU_TOKEN` 的环境变量兜底；平台密钥加密保存在 `model_catalog.platforms`，个人 MinerU Token 加密保存在 `knowledge.user_settings`。
  - 统一主图 `START → route_node → [chitchat | normal] → review_node → END`。
  - 富版式文档（PDF / Office / 图片）严格使用 `mineru-open-sdk` 解析，未配置个人 MinerU Token 时明确报错。
- **防腐层（ACL）**：严禁向前端透传 LangChain / LangGraph 原始对象。

---

## 3. 前端约束（`frontend/`）

- **品牌名称**：前端可见品牌统一为 **Universal Agent**。
- **分层铁律**：
  1. 依赖方向：`app -> features -> (protocol, shared)`。
  2. 禁止 `shared` 反向依赖 `features` 或 `app`；禁止 `features` 之间直接互相读写内部 Zustand store。
- **状态与通信**：
  - 服务端持久数据走 TanStack Query；实时流态与中断态走 Zustand，并由 `features/conversations/runtime/reducer.ts` 纯函数归约。
  - `src/protocol/` **严禁使用 `any`**，字段与后端保持 `snake_case`。
  - POST-SSE 统一通过 `shared/api/sse.ts` 解析；401 自动尝试刷新会话，公开鉴权路径除外。
- **界面、统一表格与移动端响应式规范**：
  - 遵循亮色控制台矩阵视觉令牌（主色 `#1D4ED8`，画布 `#F8FAFC`），保持轻量依赖，不引入重型组件库。
  - 下拉选择统一使用 `@/shared/components/ui/Select`，弹窗统一使用 `@/shared/components/ui/Dialog`（内置移动端留白、最大视口高度与内部滚动）。
  - 全站数据列表（模型、平台、用户、角色、邮箱池、公告等）统一复用共享 `@/shared/components/ui/DataTable` + `ColumnFilter`（基于 `@tanstack/react-table`）：表头与单元格居中、筛选放列头内（禁止在右上角另加冗余筛选下拉）、粘性表头与固定底部分页栏（左下角仅展示 `共 N 条`）。
  - 角色权限配置使用可展开/收起的三态 `PermissionTree` 组件。
  - **移动端优先适配**：工作台侧栏在 `< md` 下使用顶栏 + 滑出抽屉，控制台与设置页在 `< sm` 下使用顶部横向滑动菜单，知识库在 `< md` 下使用上下布局，触屏下操作图标常显。
- **交付门禁**：每次修改前端代码后，必须确保 `tsc -b` 与 `eslint` 0 errors。

---

## 4. 前后端通信契约铁律

- **RPC 风格**：所有接口统一 `/api/<模块>/<动作>`（**无 `/v1`**），**仅允许 `GET` 和 `POST`**，禁止 `PUT` / `PATCH` / `DELETE`。
- **鉴权与归属校验**：业务接口强制 JWT，注册/发码/登录/健康检查公开，刷新与登出使用受保护的会话 Cookie，涉及 `thread_id` / `kb_id` / `doc_id` 的操作必须校验归属权。
- **契约同步**：修改接口或 SSE 事件时，按 `docs/protocol.md` → `backend/app/modules/*/schemas.py` → `frontend/src/protocol/` 顺序同步更新。

---

## 5. AI 代理低弹窗执行与发版红线

为避免开发过程中频繁触发终端确认弹窗与重复初始化，所有 AI 代理在本仓库作业时必须遵守以下 5 条硬红线：

1. **仓库放持久化工作区**：克隆在会话持久化目录（如 `repo/`），禁止放 `/tmp`（避免容器休眠清空后重复 `git clone` / `npm ci`）。
2. **改文件 100% 走内置文件工具**：严禁在 Shell 里用 `python3 << 'EOF'`、`sed -i` 或重定向改写代码、文档或 PR 正文。
3. **单轮 Shell 上限压到 2 次**：
   - **第 1 次（合并验证）**：全部改动写完后，用一条命令一次性跑完切分支 + `tsc -b` + `eslint` + `pytest`（如需要提 Issue 也可同条执行）。
   - **第 2 次（一站式发版）**：用一条命令执行 `git add -A && git commit -m "..." && python3 scripts/gitee_mcp.py pr-ship --push --sync-base --body-file /tmp/pr_body.md --base dev`。
4. **禁用高敏 Shell 写法**：禁止在命令行中读取 token 文件（`TOKEN=$(cat ...)`）、禁止把 token 拼入 URL、禁止使用 `git reset --hard`、`git branch -D`、`git push --force` 或 `rm -rf`。
5. **相关小迭代合并同分支单次发版**：连续做多个小改动时在同分支分 commit 开发，最终单次 `pr-ship` 合入 `dev`；未经明确要求绝不合并到 `main`。

---

## Agent skills & 领域文档

- **Gitee MCP 全流程**：[docs/agents/gitee-mcp-workflow.md](docs/agents/gitee-mcp-workflow.md)（配套脚本 `scripts/gitee_mcp.py`）
- **Issue 追踪**：[docs/agents/issue-tracker.md](docs/agents/issue-tracker.md)
- **分流标签**：[docs/agents/triage-labels.md](docs/agents/triage-labels.md)
- **单一领域文档布局**：[docs/agents/domain.md](docs/agents/domain.md)
