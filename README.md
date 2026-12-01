# agent-react

通用 AI Agent 全栈一体化仓库（FastAPI + LangChain / LangGraph + PostgreSQL + Milvus 3.0 + React 19 + TypeScript）。

## 目录结构

```text
agent-react/
├── backend/    # 后端服务（FastAPI + LangGraph 编排 + RAG 检索 + 异步入库队列）
├── frontend/   # 前端工作台（React 19 + Vite 8 + Tailwind CSS + Zustand + TanStack Query）
├── deploy/     # 容器化部署编排（PostgreSQL 16 + Milvus 3.0 + MinIO + Etcd + Attu）
└── docs/       # 架构规范、前后端通信协议与交接文档
```

## 快速启动

### 1. 启动基础设施（Docker）

```powershell
cd deploy
docker compose up -d
```

### 2. 配置并启动后端（Conda）

```powershell
cd backend
# 复制环境变量模板并填入 DASHSCOPE_API_KEY / MINERU_TOKEN 等敏感配置
copy .env.example .env

# 使用 Conda 环境启动（Windows 下自动启用 SelectorEventLoop）
conda activate learn-agent
python -m app.main
```

### 3. 启动前端工作台

```powershell
cd frontend
npm install
npm run dev
```

前端默认运行于 `http://localhost:5173`，通过 Vite 代理将 `/api/*` 转发至后端 `http://127.0.0.1:8000`。

本地同时保留 `learn-agent` 时，请确认端口 8000 上运行的是从本仓库 `backend/` 启动的后端。访问 `http://127.0.0.1:8000/docs` 可检查 `GET /api/meta/models` 的响应结构，新版模型菜单依赖 `role_options` 字段。

## 文档索引

- 架构与工程规范：[docs/architecture.md](./docs/architecture.md)
- 目标架构与迁移方案：[docs/redesign.md](./docs/redesign.md)
- 前后端接口与 SSE / HITL 协议：[docs/protocol.md](./docs/protocol.md)
- 编码与工程约束：[AGENTS.md](./AGENTS.md)
