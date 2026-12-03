# agent-react

通用 AI Agent 全栈一体化仓库（FastAPI + LangChain / LangGraph + PostgreSQL + Milvus 3.0 + React 19 + TypeScript）。

## 目录结构

```text
agent-react/
├── backend/    # 后端服务（FastAPI + LangGraph 编排 + RAG 检索 + 异步入库队列）
├── frontend/   # 前端工作台（React 19 + Vite 8 + Tailwind CSS + Zustand + TanStack Query）
├── deploy/     # 容器化部署编排（PostgreSQL 16 + Milvus 3.0 + MinIO + Etcd + Attu + Redis）
└── docs/       # 架构规范、前后端通信协议与交接文档
```

## 快速启动

### 1. 启动基础设施（Docker）

```powershell
# 进入包含 Docker Compose 配置的目录。
cd deploy
# 在后台启动数据库、向量库和它们的依赖。
docker compose up -d
```

PostgreSQL 官方镜像首次初始化数据卷时执行 `deploy/postgres/init/`，创建业务表、模型目录和检查点表。已有数据卷升级时，从仓库根目录按需显式应用新增的幂等脚本。

升级已有用户模型目录时，在重启 API 和 Worker 前对应用数据库执行 [聊天模型偏好建表脚本](./deploy/postgres/init/08-chat-model-preferences.sql)。使用默认 Compose 配置时可执行

```bash
docker exec learn-agent-postgres sh -c 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB" -f /docker-entrypoint-initdb.d/08-chat-model-preferences.sql'
```

已有数据卷的升级命令如下。

```powershell
# 增加入库任务租约和索引代际。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/04-ingestion-leases.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
# 创建可撤销会话与刷新令牌轮换记录。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/05-auth-sessions.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
# 增加语音模型类型和私有音色表。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/06-speech-models.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
Get-Content -Raw -Encoding utf8 deploy/postgres/init/07-voice-profiles.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
```

### 2. 配置并启动后端（Conda）

```powershell
# 进入后端目录，使模块导入、环境文件和相对路径与配置一致。
cd backend
# 复制环境变量模板并填入 DASHSCOPE_API_KEY / MINERU_TOKEN 等敏感配置
copy .env.example .env

# 使用 Conda 环境启动（使用 Docker 已初始化的业务表，Windows 自动启用 SelectorEventLoop）
conda activate learn-agent
# 安装后端依赖，包括 Redis 客户端。
pip install -r requirements.txt
# 通过项目入口启动 Uvicorn，服务默认监听 127.0.0.1:8000。
python -m app.main
```

在第二个终端从同一个后端目录启动入库 Worker。两端共用配置和原文件目录。

```powershell
# 进入使用同一份 .env 和入库目录的后端项目。
cd backend
# 使用与 API 相同的 Conda 环境。
conda activate learn-agent
# 监听并执行已提交的 PostgreSQL 入库任务。
python -m app.worker
```

数据库使用 `identity`、`conversation`、`knowledge`、`model_catalog` 和 `checkpoint`。旧版访问令牌升级后须重新登录。首次部署应用前，先让 Docker 完成数据库初始化。

通过左下角头像 → 设置 → 模型控制台管理个人平台、模型和默认职责。新账号从空目录开始。先添加平台，再添加模型并按需绑定默认职责。要求认证的平台在保存时填写 API Key。平台密钥在 PostgreSQL 中以密文保存。

从共享目录版本切换时，使用全新 PostgreSQL 数据库执行 `deploy/postgres/init/` 中的初始化脚本。API 与 Worker 指向同一新库，Redis 使用独立的 `REDIS_KEY_PREFIX`、实例或逻辑库，旧浏览器会话需重新登录。

### 3. 启动前端工作台

```powershell
# 进入前端目录以读取 npm 脚本和 Vite 设置。
cd frontend
# 使用依赖清单与锁文件安装浏览器端和构建端依赖。
npm install
# 启动开发服务器和同源 API 代理。
npm run dev
```

前端默认运行于 `http://localhost:5173`，通过 Vite 代理将 `/api/*` 转发至后端 `http://127.0.0.1:8000`。

本地同时保留 `learn-agent` 时，请确认端口 8000 上运行的是从本仓库 `backend/` 启动的后端。访问 `http://127.0.0.1:8000/docs` 可检查 `GET /api/meta/models` 的响应结构，新版模型菜单依赖 `role_options` 字段。

### 语音对话

在模型管理中，给现有 DashScope 平台添加语音识别模型 `paraformer-realtime-v2` 和语音合成模型 `cosyvoice-v3.5-flash`，两者使用同一个已配置的百炼平台连接。试用时请在百炼控制台核对这两个模型的可用额度及用完即停状态。

通过设置侧栏的「语音」打开配置页，选择识别模型，用约 10–20 秒的本人录音创建音色。音色就绪后可先试听，再返回会话开启麦克风。会话输入区的语音设置入口也可直接打开此页。浏览器需要麦克风权限，远程部署通过 HTTPS 提供访问。识别文字沿用当前会话的 Agent，最终回复通过复刻音色播报。

### 前端依赖清单

`frontend/package.json` 由 npm 按标准 JSON 读取。以下字段说明用于维护依赖清单。安装时 npm 根据 `frontend/package-lock.json` 复现确定的依赖图，其中记录精确版本、解析来源、完整性校验和传递依赖。

| 字段 | 用途 |
| --- | --- |
| `name` | npm 项目标识 |
| `private` | 禁用意外发布 |
| `version` | 前端包版本 |
| `type` | 以 ES module 解释项目的 JavaScript 配置 |
| `scripts.dev` | 运行开发服务器及 API 代理 |
| `scripts.build` | 先检查 TypeScript，再生成 Vite 产物 |
| `scripts.lint` | 静态检查前端源码 |
| `scripts.preview` | 在本机检查已构建的页面 |
| `dependencies` | 浏览器运行和样式生成所需的依赖 |
| `devDependencies` | 类型检查、静态检查和打包所需的开发依赖 |

| 运行或构建依赖 | 用途 |
| --- | --- |
| `react`、`react-dom` | 组件、渲染和浏览器挂载 |
| `react-router-dom` | 登录、工作区和设置页导航 |
| `zustand` | 会话运行状态、挂载项及其他本地状态 |
| `@tanstack/react-query` | 管理会话、知识库和模型目录的服务端查询 |
| `@radix-ui/react-dialog`、`@radix-ui/react-popover` | 弹窗和浮层的焦点、键盘操作及可访问语义 |
| `@radix-ui/react-select`、`@radix-ui/react-switch`、`@radix-ui/react-tabs` | 下拉选择、开关和选项卡 |
| `lucide-react`、`motion`、`sonner` | 操作图标、界面动画和反馈通知 |
| `react-dropzone` | 从文件对话框或拖放动作接收上传 |
| `react-markdown`、`remark-gfm` | 显示 Markdown、表格和任务列表 |
| `highlight.js`、`rehype-highlight` | 识别并着色 Markdown 代码块 |
| `tailwindcss`、`@tailwindcss/vite` | 为应用生成样式并接入 Vite 构建 |
| `clsx`、`tailwind-merge` | 按条件组合类名并去掉冲突的 Tailwind 类 |
| `typescript`、`@types/node`、`@types/react`、`@types/react-dom` | 检查 Node 构建配置和 React 应用类型 |
| `vite`、`@vitejs/plugin-react` | 开发代理、生产打包和 React 热更新 |
| `eslint`、`@eslint/js`、`typescript-eslint`、`globals` | 分析 JavaScript 和 TypeScript 代码 |
| `eslint-plugin-react-hooks`、`eslint-plugin-react-refresh` | 检查 Hooks 和热更新约束 |

## 文档索引

- 架构与工程规范：[docs/architecture.md](./docs/architecture.md)
- 数据库架构与字段字典：[docs/database.md](./docs/database.md)
- 目标架构与迁移方案：[docs/redesign.md](./docs/redesign.md)
- 前后端接口与 SSE / HITL 协议：[docs/protocol.md](./docs/protocol.md)
- 编码与工程约束：[AGENTS.md](./AGENTS.md)
