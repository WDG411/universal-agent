# Universal Agent (`agent-react`)

面向真实生产场景的全栈通用 AI Agent 工作台，基于 **FastAPI + LangChain / LangGraph + PostgreSQL 16 + Milvus 3.0 + MinIO + Redis + RabbitMQ + LiveKit SFU + React 19 + TypeScript** 构建（配套 Android 原生客户端），覆盖自动编排、实时流式直出与回复后后台异步合规审核、人工介入（HITL）、高精度 RAG 知识库、LiveKit WebRTC + 全双工 24kHz PCM WebSocket 双协议实时语音对话与双层 Barge-in、多租户模型目录与免费额度熔断、会话置顶以及 RBAC 管理控制台。

## 在线体验

线上演示站点已部署并持续跟随 `main` 分支自动构建与验收上线：

- **访问地址**：<https://agent.wdg.ccwu.cc>（IPv6 直连）
- **存活探针与在线版本**：`GET https://agent.wdg.ccwu.cc/health`
- **全量依赖就绪探针**：`GET https://agent.wdg.ccwu.cc/health/ready`（实测 PostgreSQL、Redis、MinIO、Milvus）

### 线上已开放能力

- **账号与安全**：支持邮箱验证码注册、**用户名或邮箱**双模式登录；应用主密钥统一收口为 `APP_SECRET_KEY`；所有敏感凭据（模型 API Key、MinerU Token、用户密码、SMTP 密码）响应体采用 `RSA-OAEP-2048/SHA-256 + AES-256-GCM`（`enc:v1:...`）端到端加密传输并由前端本地解密展示。
- **智能对话、会话置顶与回复后异步合规审核**：主图按 `意图 → 闲聊 / 正常 → END` 自动编排，逐 Token 实时直出前端直至本轮完结，不因串行审核阻塞首字输出；回复完成后由后台 `PostReplyComplianceCoordinator` 异步复核并争抢会话检查点写锁回写，命中规则条款时经用户级 `GET /api/chat/events` 实时推送违规替换卡片；支持会话置顶（`POST /api/chat-thread/pin`）、工具调用、执行过程实时可视化、POST-SSE 弱网断线续传（`Last-Event-ID`）与 HITL 人工决策/补充输入卡片。
- **知识库与高精度检索（RAG）**：原始文档与解析断点持久化至 MinIO 独立业务桶，支持 Markdown/纯文本直读、MinerU 富版式解析（PDF / Office / 图片）及解析后 `document_repair` 版式修复优化；支持按文档独立指定向量模型、父子分块、多查询扩展、多集合 RRF 融合与重排、独立召回测试面板及回答来源溯源。
- **LiveKit WebRTC + 全双工 WS 双协议实时语音对话、Silero VAD、Two-Pass ASR 与 CosyVoice2-0.5B**：
  - **LiveKit WebRTC 双通道（默认首选，`auto` 模式不可用时自动无缝回退）**：通过自托管 LiveKit SFU（`GET /api/voice/webrtc/status`、`POST /api/voice/webrtc/session`，支持 `client_asr` / `client_tts`）建立全双工 Opus 音频通道（24kHz PCM 下行音轨 + 浏览器/移动端原生 WebRTC AEC/NS/AGC）与可靠 DataChannel 控制信令（含 `vad_state.amplitude` 与 `transcript_partial` 实时字幕），后端接入 **16kHz Silero VAD（280ms 预滚缓冲）**，显著压低端到端通话延迟；
  - **经典全双工通道与端侧合成**：同时完整兼容单连接 SSE 语音流（`POST /api/voice/chat/stream`）与**全双工 24kHz PCM 二进制 WebSocket 语音通道**（`WS /api/voice/ws`，支持 `stream_pcm: true` 增量推流与 `client_tts: true` 端侧零延迟合成模式）；
  - **两层智能 Barge-in 打断**：客户端先以声学门控（时长 + RMS 能量）滤除短促杂音与回声并柔和压低播报音量（Ducking），再由后端 `POST /api/voice/barge-in` 结合当前播报上下文做语义意图判定，区分附和语与真正的新指令；
  - **Two-Pass ASR 与 CosyVoice2-0.5B 多引擎音色**：采用 **Two-Pass ASR**（流式 **Zipformer** 排在首位提供实时 `transcript_partial` 字幕，停顿后由内置离线 `SenseVoiceSmall` 精修最终文本；模型归档于 MinIO 并按需缓存至 XDG 目录，向 Android 客户端开放 `/api/voice/asr-model/info`、`/api/voice/asr-model/download` 与 `/api/voice/asr-model/streaming-zipformer/download` 离线模型包下载）；系统音色提供本地 GPU **CosyVoice2-0.5B**（6 个音色，其中前 2 位为专属克隆音色）与 3 个微软免费 Edge TTS 神经音色（`Xiaoxiao` 晓晓、`Yunxi` 云希、`HiuMaan` 晓曼·粤语），全链路支持语速调节；个人音色支持云端复刻（DashScope）与自有模型包流式上传至 MinIO（自动识别 **Piper ONNX** 与 **GPT-SoVITS** 自定义音色），无跨音色静默降级。
- **多租户个人模型控制台与免费额度熔断**：按账号加密隔离保存模型平台连接与默认职责（含 `vision` 视觉模态与 `document_repair` 职责），支持一键同步百炼模型、查看实时限流定价、追踪免费额度消耗与到期时间，并在上游返回百炼 403 `AllocationQuota.FreeTierOnly` 时即时触发模型额度耗尽熔断标记。
- **RBAC 系统管理控制台**：面向管理员提供 Recharts 数据大屏（DAU、运行明细、RAG 入库流水线、模型资产分布）、用户/角色/接口权限矩阵、系统提示词与合规规则管理、多发信邮箱池轮询与顶部公告栏。
- **Android 原生客户端与秒级发版推送**：配套 Android 原生客户端支持端侧离线 Zipformer / SenseVoiceSmall 语音识别、`client_asr` / `client_tts` 与 LiveKit WebRTC 通话；CI 构建完成后通过 `POST /api/app/android-release/webhook` 写入最新版本元数据，并经 `/api/app/android-release/events` SSE 通道向在线客户端实时推送更新通知。

> **使用提示**：站点支持邮箱验证码自主注册，可使用用户名或邮箱登录。服务端**不提供**公共模型 API Key 或公共 `MINERU_TOKEN` 兜底，所有云端凭据均按账号可逆加密隔离存库；登录后前往左下角头像 → **通用 → 模型控制台**（`/settings`）添加个人模型平台即可开始对话（解析 PDF/Office/图片需在 **通用 → 知识库** 配置个人 MinerU Token）。

## 技术栈

| 层级 | 技术选型 |
| --- | --- |
| **后端服务** | FastAPI、LangChain / LangGraph（持久化 Checkpoint）、RabbitMQ 事务性发件箱与阶梯重试/DLQ 事件总线（`RABBITMQ_ENABLED`）、LiveKit SFU 实时语音管线（Silero VAD + Two-Pass ASR + CosyVoice2-0.5B）、独立异步入库 Worker |
| **数据与存储** | PostgreSQL 16（7 个 Schema，含 `infra.outbox_events` / `infra.consumed_events`，全库逻辑外键规范与统一 `PgListenLoop` 监听）、RabbitMQ（`agent.events` / `10s->60s->300s` 阶梯重试 / `agent.dlq`）、Milvus 3.0、MinIO（知识库原文/断点、自有音色包与系统语音模型）、Redis（RBAC/列表缓存、限流、幂等、SSE Streams、实时指标与发版推送） |
| **前端工作台** | React 19、TypeScript（strict）、Vite 8、Vitest、Tailwind CSS v4、Zustand、TanStack Query / Table、Recharts（按需懒加载）、LiveKit Client（按需动态加载）、Radix UI |

## 目录结构

```text
agent-react/
├── backend/    # 后端服务（FastAPI + LangGraph 编排 + 回复后异步合规审核 + RAG 检索 + LiveKit WebRTC/WS/SSE 语音 + RBAC/控制台 + 安卓发版推送 + 异步入库 Worker）
├── frontend/   # 前端工作台（React 19 + Vite 8 + Vitest + Tailwind CSS v4 + Zustand + TanStack Query/Table + Recharts + LiveKit Client）
├── deploy/     # 容器化部署编排（PostgreSQL 16 + Milvus 3.0 + MinIO + Etcd + Attu + Redis + RabbitMQ）与 SQL 迁移脚本
├── docs/       # 架构规范、数据库字典、前后端通信协议与对外发布契约
├── scripts/    # 自动化运维与协作脚本（verify.py 本地只读校验、db_migrate.py 数据库增量迁移、gitee_mcp.py 发版与 GitHub 镜像）
└── Makefile    # 标准化只读校验入口（verify / verify-backend / verify-frontend）
```

## 本地快速启动

### 1. 启动基础设施（Docker）

```powershell
cd deploy
docker compose up -d
```

PostgreSQL 首次初始化数据卷时自动执行 `deploy/postgres/init/` 下的 v2.0 基线脚本（`01-schema.sql`、`02-checkpoint.sql`），包含 `identity`、`conversation`、`model_catalog`、`knowledge`、`system`、`infra`、`checkpoint` 共 7 个 Schema。存量库升级请在仓库根目录执行增量迁移：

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

### 3. 启动前端工作台（Node.js 22+）

```powershell
cd frontend
npm install
npm run dev
```

前端默认运行于 `http://localhost:5173`，通过 Vite 代理将 `/api/*` 转发至后端 `http://127.0.0.1:8000`。

## 文档索引

- 架构与工程规范：[docs/architecture.md](./docs/architecture.md)
- 数据库架构与字段字典：[docs/database.md](./docs/database.md)
- 前后端接口与 SSE / WS / WebRTC / HITL 协议：[docs/protocol.md](./docs/protocol.md)
- 对外发布与验收契约：[docs/deploy-contract.md](./docs/deploy-contract.md)
- 数据库增量迁移规范：[deploy/postgres/migrations/README.md](./deploy/postgres/migrations/README.md)
- 编码与工程约束：[AGENTS.md](./AGENTS.md)
