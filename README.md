# agent-react

通用 AI Agent 全栈一体化仓库（FastAPI + LangChain / LangGraph + PostgreSQL 16 + Milvus 3.0 + Redis + React 19 + TypeScript）。

## 目录结构

```text
agent-react/
├── backend/    # 后端服务（FastAPI + LangGraph 编排 + RAG 检索 + 语音对话 + 异步入库 Worker）
├── frontend/   # 前端工作台（React 19 + Vite 8 + Tailwind CSS v4 + Zustand + TanStack Query/Table）
├── deploy/     # 容器化部署编排（PostgreSQL 16 + Milvus 3.0 + MinIO + Etcd + Attu + Redis）
└── docs/       # 架构规范、数据库字典、前后端通信协议与演进方案
```

## 快速启动

### 1. 启动基础设施（Docker）

```powershell
# 进入包含 Docker Compose 配置的目录。
cd deploy
# 在后台启动数据库、向量库、Redis 和它们的依赖。
docker compose up -d
```

PostgreSQL 官方镜像首次初始化数据卷时按顺序执行 `deploy/postgres/init/01`–`09`，创建业务表、模型目录、检查点表与索引。已有数据卷升级时，从仓库根目录按需显式应用新增的幂等脚本：

```powershell
# 04：增加入库任务租约和索引代际。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/04-ingestion-leases.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
# 05：创建可撤销会话与刷新令牌轮换记录。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/05-auth-sessions.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
# 06–07：增加语音模型类型（asr / tts）和私有音色表。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/06-speech-models.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
Get-Content -Raw -Encoding utf8 deploy/postgres/init/07-voice-profiles.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
# 08：补充多租户目录外键校验与过期会话清理复合索引。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/08-review-indexes.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
# 09：创建用户级知识库解析设置表（knowledge.user_settings，保存个人加密 MinerU Token）。
Get-Content -Raw -Encoding utf8 deploy/postgres/init/09-knowledge-parser-settings.sql | docker compose -f deploy/docker-compose.yml exec -T postgres sh -ec 'psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"'
```

### 2. 配置并启动后端（Conda）

```powershell
# 进入后端目录，使模块导入、环境文件和相对路径与配置一致。
cd backend
# 复制环境变量模板（生产环境请替换 JWT_SECRET_KEY 与 MODEL_API_KEY_ENCRYPTION_SECRET）
copy .env.example .env

# 使用 Conda 环境启动（使用 Docker 已初始化的业务表，Windows 自动启用 SelectorEventLoop）
conda activate learn-agent
# 安装后端依赖，包括 Redis 客户端。
pip install -r requirements.txt
# 通过项目入口启动 Uvicorn，服务默认监听 127.0.0.1:8000。
python -m app.main
```

在第二个终端从同一个后端目录启动入库 Worker。两端共用 `.env` 配置和原文件目录：

```powershell
# 进入使用同一份 .env 和入库目录的后端项目。
cd backend
# 使用与 API 相同的 Conda 环境。
conda activate learn-agent
# 监听并执行已提交的 PostgreSQL 入库任务。
python -m app.worker
```

数据库使用 `identity`、`conversation`、`knowledge`、`model_catalog` 和 `checkpoint`。旧版访问令牌升级后须重新登录。首次部署应用前，先让 Docker 完成数据库初始化。

#### 个人凭证与设置说明（无服务端公共兜底）

服务端**不提供**任何公共模型 API Key 或公共 `MINERU_TOKEN` 兜底，所有云端凭证均按账号加密隔离保存在 PostgreSQL：

- **模型平台与默认职责**：通过左下角头像 → **通用** → **模型控制台**（`/settings`）管理个人平台、模型和默认职责。新账号从空目录开始，先添加平台（要求认证的平台须填写 API Key），再手动添加或点击「同步百炼模型」导入模型，并按需绑定默认职责。DashScope 平台支持在列表中查看实时「限流与定价」。
- **富格式文档解析（MinerU）**：通过左下角头像 → **通用** → **知识库**（`/settings/knowledge`）配置个人 MinerU API Token，用于 PDF / Office / 图片等富版式文档的高精度解析。未配置个人 Token 时，富格式文档入库会明确提示去设置页配置。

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

本地同时保留旧版 `learn-agent` 时，请确认端口 8000 上运行的是从本仓库 `backend/` 启动的后端。访问 `http://127.0.0.1:8000/docs` 可检查 `GET /api/meta/models` 的响应结构，新版模型菜单依赖 `role_options` 字段。

### 语音对话

在模型控制台中，给现有 DashScope 平台添加（或通过百炼语音导入）语音识别模型（如 `paraformer-realtime-v2`）和语音合成模型（如 `cosyvoice-v3.5-flash` 或 Sambert 系统音色），两者复用同一个已配置的百炼平台连接。试用时请在百炼控制台核对对应模型的可用额度及用完即停状态。

通过设置侧栏的 **语音**（`/settings/voice`）打开配置页，选择识别模型，选择系统音色或用约 10–20 秒的本人录音创建私有复刻音色。音色就绪后可先试听，再返回会话开启麦克风。会话输入区的语音入口也可直接打开此页。浏览器需要麦克风权限，远程部署通过 HTTPS 提供访问。识别文字沿用当前会话的 Agent，最终回复通过所选音色播报。

### 前端依赖清单

`frontend/package.json` 由 npm 按标准 JSON 读取，安装时根据 `frontend/package-lock.json` 复现确定的依赖图。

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
| `react-router-dom` | 登录、工作区与设置页（`/settings`、`/settings/knowledge`、`/settings/voice`）导航 |
| `zustand` | 会话运行状态、挂载项及其他本地状态 |
| `@tanstack/react-query` | 管理会话、知识库、语音与模型目录的服务端查询 |
| `@tanstack/react-table` | 模型与平台控制台的数据排序、分页与表格渲染 |
| `@radix-ui/react-dialog`、`@radix-ui/react-popover` | 弹窗与列筛选浮层的焦点、键盘操作及可访问语义 |
| `@radix-ui/react-select`、`@radix-ui/react-switch`、`@radix-ui/react-tabs` | 全站统一的自定义下拉选择、开关和选项卡 |
| `@ricky0123/vad-web`、`onnxruntime-web` | 浏览器端人声活动检测（VAD）与语音端点切分 |
| `lucide-react`、`motion`、`sonner` | 操作图标、界面动画和反馈通知 |
| `react-dropzone` | 从文件对话框或拖放动作接收上传 |
| `react-markdown`、`remark-gfm` | 显示 Markdown、表格和任务列表 |
| `highlight.js`、`rehype-highlight` | 识别并着色 Markdown 代码块 |
| `tailwindcss`、`@tailwindcss/vite` | 为应用生成样式并接入 Vite 构建 |
| `clsx`、`tailwind-merge` | 按条件组合类名并去掉冲突的 Tailwind 类 |
| `typescript`、`@types/node`、`@types/react`、`@types/react-dom` | 检查 Node 构建配置和 React 应用类型 |
| `vite`、`@vitejs/plugin-react`、`vite-plugin-static-copy` | 开发代理、生产打包、React 热更新与 VAD/ONNX 静态资源拷贝 |
| `eslint`、`@eslint/js`、`typescript-eslint`、`globals` | 分析 JavaScript 和 TypeScript 代码 |
| `eslint-plugin-react-hooks`、`eslint-plugin-react-refresh` | 检查 Hooks 和热更新约束 |

## 文档索引

- 架构与工程规范：[docs/architecture.md](./docs/architecture.md)
- 数据库架构与字段字典：[docs/database.md](./docs/database.md)
- 目标架构与迁移方案：[docs/redesign.md](./docs/redesign.md)
- 前后端接口与 SSE / HITL 协议：[docs/protocol.md](./docs/protocol.md)
- 编码与工程约束：[AGENTS.md](./AGENTS.md)
