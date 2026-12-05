# agent-react

通用 AI Agent 全栈一体化仓库（FastAPI + LangChain / LangGraph + PostgreSQL 16 + Milvus 3.0 + Redis + React 19 + TypeScript）。

## 目录结构

```text
agent-react/
├── backend/    # 后端服务（FastAPI + LangGraph 编排 + RAG 检索 + 语音对话 + RBAC/控制台 + 异步入库 Worker）
├── frontend/   # 前端工作台（React 19 + Vite 8 + Tailwind CSS v4 + Zustand + TanStack Query/Table + Recharts）
├── deploy/     # 容器化部署编排（PostgreSQL 16 + Milvus 3.0 + MinIO + Etcd + Attu + Redis）与 SQL 迁移脚本
├── docs/       # 架构规范、数据库字典、前后端通信协议与对外发布契约
└── scripts/    # 自动化运维与协作脚本（db_migrate.py 数据库增量迁移、gitee_mcp.py 发版）
```

## 快速启动

### 1. 启动基础设施（Docker）

```powershell
# 进入包含 Docker Compose 配置的目录。
cd deploy
# 在后台启动数据库、向量库、Redis 和它们的依赖。
docker compose up -d
```

PostgreSQL 官方镜像首次初始化数据卷时自动执行 `deploy/postgres/init/` 下的两个基线脚本（`01-schema.sql` 业务表与索引、`02-checkpoint.sql` LangGraph 检查点表），开箱即用。

- 数据库包含 `identity`、`conversation`、`model_catalog`、`knowledge`、`system` 和 `checkpoint` 六个 Schema，**全库统一采用逻辑外键规范**（无物理外键，关联一致性与级联清理由后端应用层事务显式维护）。
- 存量库后续升级请在仓库根目录执行增量迁移（保留全部历史数据）：
  ```powershell
  python scripts/db_migrate.py status
  python scripts/db_migrate.py up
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

#### 个人凭证与设置说明（无服务端公共兜底）

服务端**不提供**任何公共模型 API Key 或公共 `MINERU_TOKEN` 兜底，所有云端凭证均按账号加密隔离保存在 PostgreSQL：

- **模型平台与默认职责**：通过左下角头像 → **通用** → **模型控制台**（`/settings`）管理个人平台、模型和默认职责。新账号从空目录开始，先添加平台（要求认证的平台须填写 API Key），再手动添加或点击「同步百炼模型」导入模型，并按需绑定默认职责。DashScope 平台支持在列表中查看实时「限流与定价」。
- **富格式文档解析（MinerU）**：通过左下角头像 → **通用** → **知识库**（`/settings/knowledge`）配置个人 MinerU API Token，用于 PDF / Office / 图片等富版式文档的高精度解析。未配置个人 Token 时，富格式文档入库会明确提示去设置页配置。

#### 系统管理控制台（`/console`）

具备 `console:access` 权限的管理员可进入控制台，内置 6 大模块：
- **数据大屏**（`/console/analytics`）：基于 Recharts 呈现 DAU、对话执行量与平均耗时、RAG 入库流水线、模型资产分布、活跃用户 Top 5 与逐日运行明细。
- **用户管理 / 角色管理 / 接口管理 / 发信邮箱池 / 系统公告**：支持 RBAC 细粒度权限矩阵、多发信邮箱优先级轮询与连通性测试、工作台顶部轮播公告与详情弹窗。

### 3. 启动前端工作台

```powershell
# 进入前端目录以读取 npm 脚本和 Vite 设置。
cd frontend
# 使用依赖清单与锁文件安装浏览器端和构建端依赖（需要 Node.js 20+）。
npm install
# 启动开发服务器和同源 API 代理。
npm run dev
```

前端默认运行于 `http://localhost:5173`，通过 Vite 代理将 `/api/*` 转发至后端 `http://127.0.0.1:8000`。

### 语音对话

在模型控制台中，给现有 DashScope 平台添加（或通过百炼语音导入）语音识别模型（如 `paraformer-realtime-v2`）和语音合成模型（如 `cosyvoice-v3.5-flash` 或 `qwen-audio-3.1-tts-flash`），两者复用同一个已配置的百炼平台连接。试用时请在百炼控制台核对对应模型的可用额度及用完即停状态。

通过设置侧栏的 **语音**（`/settings/voice`）打开配置页，选择识别模型，选择系统音色或用约 10–20 秒的本人录音创建私有复刻音色。音色就绪后可先试听，再返回会话开启麦克风。会话输入区的语音入口也可直接打开此页。浏览器需要麦克风权限，远程部署通过 HTTPS 提供访问。识别文字沿用当前会话的 Agent，最终回复通过所选音色播报。

## 文档索引

- 架构与工程规范：[docs/architecture.md](./docs/architecture.md)
- 数据库架构与字段字典：[docs/database.md](./docs/database.md)
- 前后端接口与 SSE / HITL 协议：[docs/protocol.md](./docs/protocol.md)
- 对外发布与验收契约：[docs/deploy-contract.md](./docs/deploy-contract.md)
- 数据库增量迁移规范：[deploy/postgres/migrations/README.md](./deploy/postgres/migrations/README.md)
- 编码与工程约束：[AGENTS.md](./AGENTS.md)
