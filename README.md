# Universal Agent (`agent-react`)

面向真实生产场景的全栈通用 AI Agent 工作台，基于 **FastAPI + LangChain / LangGraph + PostgreSQL 16 + Milvus 3.0 + MinIO + Redis + React 19 + TypeScript** 构建，覆盖自动编排、实时流式输出与并行旁路合规拦截、人工介入（HITL）、高精度 RAG 知识库、实时语音对话与多引擎个人音色管理、多租户模型目录以及 RBAC 管理控制台。

## 在线体验

线上演示站点已部署并持续跟随 `main` 分支自动构建与验收上线：

- **访问地址**：<https://agent.wdg.ccwu.cc>（IPv6 主入口）/ <https://agent.wdg.ccwu.cc:8444>（IPv4 备用入口）
- **存活探针与在线版本**：`GET https://agent.wdg.ccwu.cc/health`
- **全量依赖就绪探针**：`GET https://agent.wdg.ccwu.cc/health/ready`（实测 PostgreSQL、Redis、MinIO、Milvus）

### 线上已开放能力

- **账号与安全**：支持邮箱验证码注册、**用户名或邮箱**双模式登录；应用主密钥统一收口为 `APP_SECRET_KEY`（兼容旧 `JWT_SECRET_KEY`）；所有敏感凭据（模型 API Key、MinerU Token、用户密码、SMTP 密码）响应体采用 `RSA-OAEP-2048/SHA-256 + AES-256-GCM`（`enc:v1:...`）端到端加密传输并由前端本地解密展示。
- **智能对话、实时流式与并行合规拦截**：主图按 `意图 → 闲聊 / 正常 → END` 自动编排，逐 Token 实时直出前端的同时由旁路合规监护器并行审查，命中规则条款时立即中断输出并替换为合规告警卡片；支持工具调用、执行过程实时可视化、POST-SSE 弱网断线续传（`Last-Event-ID`）与 HITL 人工决策/补充输入卡片。
- **知识库与高精度检索（RAG）**：原始文档与解析断点持久化至 MinIO 独立业务桶，支持 Markdown/纯文本直读与 MinerU 富版式解析（PDF / Office / 图片），提供父子分块、多查询扩展、RRF 融合与重排、独立召回测试面板及回答来源溯源。
- **语音对话与多引擎个人音色**：
  - 内置免费本地 `SenseVoiceSmall` 离线语音识别（系统模型归档于 MinIO `voice-models/system/sensevoice-small/`，免受 GC 清理，按需缓存至 XDG 缓存目录 `$XDG_CACHE_HOME/agent-react/voice`，默认 `~/.cache/agent-react/voice`）+ 6 个微软免费中文神经系统音色（晓晓、云希、晓伊、云健、云扬、云夏），支持全链路语速调节；
  - 个人音色支持云端复刻（DashScope）以及自有模型包流式上传至 MinIO（基于 OCP 策略注册表自动识别 **Piper ONNX** 与 **GPT-SoVITS**），本地按需解压至 XDG 缓存目录并由临时目录与 LRU 容量上限保护，无跨音色静默降级。
- **多租户个人模型控制台**：按账号加密隔离保存模型平台连接与默认职责，支持一键同步百炼模型与查看实时限流定价。
- **RBAC 系统管理控制台**：面向管理员提供 Recharts 数据大屏（DAU、运行明细、RAG 入库流水线、模型资产分布）、用户/角色/接口权限矩阵、系统提示词与合规规则管理、多发信邮箱池轮询与顶部公告栏。

> **使用提示**：站点支持邮箱验证码自主注册，可使用用户名或邮箱登录。服务端**不提供**公共模型 API Key 或公共 `MINERU_TOKEN` 兜底，所有云端凭据均按账号可逆加密隔离存库；登录后前往左下角头像 → **通用 → 模型控制台**（`/settings`）添加个人模型平台即可开始对话（解析 PDF/Office/图片需在 **通用 → 知识库** 配置个人 MinerU Token）。

## 技术栈

| 层级 | 技术选型 |
| --- | --- |
| **后端服务** | FastAPI、LangChain / LangGraph（持久化 Checkpoint）、独立异步入库 Worker |
| **数据与存储** | PostgreSQL 16（6 Schema、全库逻辑外键规范）、Milvus 3.0、MinIO（知识库原文/断点、自有音色包与系统语音模型）、Redis（RBAC/列表缓存、限流、幂等、SSE Streams、实时指标） |
| **前端工作台** | React 19、TypeScript（strict）、Vite 8、Tailwind CSS v4、Zustand、TanStack Query / Table、Recharts、Radix UI |

## 目录结构

```text
agent-react/
├── backend/    # 后端服务（FastAPI + LangGraph 编排 + 并行合规审查 + RAG 检索 + 语音对话 + RBAC/控制台 + 异步入库 Worker）
├── frontend/   # 前端工作台（React 19 + Vite 8 + Tailwind CSS v4 + Zustand + TanStack Query/Table + Recharts）
├── deploy/     # 容器化部署编排（PostgreSQL 16 + Milvus 3.0 + MinIO + Etcd + Attu + Redis）与 SQL 迁移脚本
├── docs/       # 架构规范、数据库字典、前后端通信协议与对外发布契约
└── scripts/    # 自动化运维与协作脚本（db_migrate.py 数据库增量迁移、gitee_mcp.py 发版）
```

## 本地快速启动

### 1. 启动基础设施（Docker）

```powershell
cd deploy
docker compose up -d
```

PostgreSQL 首次初始化数据卷时自动执行 `deploy/postgres/init/` 下的基线脚本（`01-schema.sql`、`02-checkpoint.sql`），包含 `identity`、`conversation`、`model_catalog`、`knowledge`、`system`、`checkpoint` 六个 Schema。存量库升级请在仓库根目录执行增量迁移：

```powershell
python scripts/db_migrate.py status
python scripts/db_migrate.py up
```

### 2. 启动后端与入库 Worker（Conda）

```powershell
cd backend
copy .env.example .env
conda activate learn-agent
pip install -r requirements.txt
# 启动 API 服务（默认监听 127.0.0.1:8000）
python -m app.main
```

在第二个终端同一目录下启动异步入库 Worker：

```powershell
cd backend
conda activate learn-agent
python -m app.worker
```

### 3. 启动前端工作台（Node.js 20+）

```powershell
cd frontend
npm install
npm run dev
```

前端默认运行于 `http://localhost:5173`，通过 Vite 代理将 `/api/*` 转发至后端 `http://127.0.0.1:8000`。

## 文档索引

- 架构与工程规范：[docs/architecture.md](./docs/architecture.md)
- 数据库架构与字段字典：[docs/database.md](./docs/database.md)
- 前后端接口与 SSE / HITL 协议：[docs/protocol.md](./docs/protocol.md)
- 对外发布与验收契约：[docs/deploy-contract.md](./docs/deploy-contract.md)
- 数据库增量迁移规范：[deploy/postgres/migrations/README.md](./deploy/postgres/migrations/README.md)
- 编码与工程约束：[AGENTS.md](./AGENTS.md)
