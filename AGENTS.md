# AGENTS.md — `agent-react`（Universal Agent 全栈一体化仓库）

本文件用于指导任意 AI 编码代理（不依赖特定账号记忆或个人技能）在 `agent-react` 仓库中遵循既定架构、工程规范、UI 规范与 Gitee MCP 发版流程。
在修改架构、接口或核心模块前，请先阅读 [docs/architecture.md](./docs/architecture.md) 与 [docs/protocol.md](./docs/protocol.md)。

---

## 1. 仓库布局

```text
agent-react/
├── backend/    # FastAPI + LangChain / LangGraph + PostgreSQL + Milvus 3.0 + MinIO + Redis + RabbitMQ + RAG + LiveKit WebRTC/WS 语音 + RBAC + 邮箱池 + 数据大屏 + Android 发版推送
├── frontend/   # React 19 + TypeScript (strict) + Vite 8 + Tailwind CSS v4 + Zustand + TanStack Query/Table + Recharts + LiveKit Client（按需动态加载）
├── deploy/     # Docker Compose（Postgres 容器 learn-agent-postgres / 库与用户 learn_agent，含 RabbitMQ）、初始化基线 SQL 与增量迁移目录
├── docs/       # 架构蓝图（architecture.md）、数据库字典（database.md）、契约（protocol.md、deploy-contract.md）与代理规范（agents/）
├── scripts/    # 跨账号复用的自动化脚本：verify.py（本地只读验证）、gitee_mcp.py（发版与 GitHub 镜像同步）、db_migrate.py（PostgreSQL 增量迁移）
└── Makefile    # 标准化只读验证目标（verify / verify-backend / verify-frontend）
```

---

## 2. 后端约束（`backend/`）

- **环境管理**：使用 **Conda**（`environment.yml` + `requirements.txt`），**禁止**引入 `uv` 或生成 `uv.lock`。
- **持久化、逻辑外键与异步**：
  - 使用 Docker PostgreSQL（共 7 个 Schema：业务 Schema 为 `identity`、`conversation`、`knowledge`、`model_catalog`、`system`、`infra`，LangGraph 使用 `checkpoint`）、Milvus 3.0、MinIO（知识库原文件与解析检查点、自有音色包及系统离线语音模型，实现零本地磁盘持久化）、Redis 与 RabbitMQ（Transactional Outbox + 阶梯延迟重试 + 死信队列 + 幂等消费）；全异步 I/O；Windows 下 `uvicorn` 与 Worker 必须保留 `SelectorEventLoop`。
  - **全库逻辑外键红线**：全库 SQL（`deploy/postgres/init/01-schema.sql`）与全部 SQLAlchemy ORM 模型**严禁声明物理 `FOREIGN KEY` / `REFERENCES` 约束**（由 `backend/tests/test_db_orm_alignment.py` 自动化门禁校验）。所有实体关联一致性与级联清理必须在后端仓储/服务层的数据库事务中显式完成（如 `ConsoleRepository.delete_user`、`delete_role`、`ChatThreadRepository.delete`、`KnowledgeRepository.delete_kb/delete_document`、`cleanup_expired_sessions`）。
  - **Redis 基础设施（全部遵循可重建 + 故障静默降级原则）**：
    - 两层解耦 RBAC 热点缓存：`rbac:user_roles:{user_id}` + `rbac:role_perms:{role_code}`（86400s TTL，$O(1)$ 精准失效）；
    - 控制台列表与配置缓存（`console:mail_accounts` 仅存密文、`console:roles`、`console:permissions`、`console:apis`、`console:announcements`、`sys:announcements:active`、`sys:setting:{key}`，均为 86400s TTL）与百炼配额缓存（`bailian:quotas:{platform_id}`，1800s TTL，支持 `force_refresh`）；
    - ZSET 原子滑动窗口限流（`enforce_rate_limit`）与关键创建接口 `Idempotency-Key` 幂等防重（`app/infra/idempotency.py`）；
    - 对话 SSE 断线续传缓冲（Redis Streams `run:stream:{run_id}` + `GET /api/chat/runs/{run_id}/events` 按 `Last-Event-ID` 补拉）；
    - 实时运行指标采集（HyperLogLog DAU + 5 分钟在线 ZSET + 日维度 HASH），由后台 `daily_metrics_flush` 定时幂等刷盘至 `system.daily_metrics`；
    - Android 发版持久化兜底（`app:android_release:latest`，30 天 TTL），支撑 `POST /api/app/android-release/webhook` 与 `/api/app/android-release/events` SSE 实时推送。
- **RBAC、统一主密钥、凭证加密与数据库迁移**：
  - `identity` 下维护标准 RBAC 四表（`roles`、`permissions`、`role_permissions`、`user_roles`），每名用户单一主角色，后端接口统一通过 `Depends(require_permission("..."))` 鉴权。
  - `identity.users.email` 为必填唯一字段，注册提供实时查重（`GET /api/auth/check-availability`）并强制校验 6 位 Redis 邮箱验证码；用户密码采用 `AES-256-GCM`（`aesgcm$`）可逆加密存库（兼容历史 Argon2 并在登录时自动升级）。
  - **统一主密钥与端到端密文传输**：应用主密钥统一收口为 `APP_SECRET_KEY`，JWT 签名、用户密码与 Fernet 凭据存库均按用途派生；所有敏感凭据（模型 API Key、MinerU Token、用户密码、SMTP 密码）响应体经 `app/core/crypto.py` 采用 `RSA-OAEP-2048/SHA-256 + AES-256-GCM`（`enc:v1:`）信封加密传输，前端 `shared/lib/secretTransport.ts` 本地解密展示。
  - 系统级治理表统一放在独立 `system` schema 下（`settings`、`announcements`、`mail_accounts`、`daily_metrics`、`schema_migrations`）；跨模块共享的 Fernet 凭据加解密原语统一位于 `app/core/crypto.py`。
  - **基线 + 增量迁移**：`deploy/postgres/init/01-schema.sql` 作为 v2.0 空库初始化基线；后续表结构演进统一向 `deploy/postgres/migrations/NNN_desc.sql` 追加只增不改的编号 SQL，通过 `python3 scripts/db_migrate.py up` 事务执行。
- **分层与设计模式铁律**（由 `backend/tests/test_internal_imports.py` 自动化 AST 门禁强制校验）：
  1. 模块内部遵循 `router -> service -> repository`。复杂模块按单一职责（SRP）拆分并对外提供 Facade（如 `modules/console/service.py` 组合 6 个子域服务，`modules/models/service.py` 组合百炼与语音子域服务，`modules/knowledge/service.py` 组合文档与向量清理协作者，`infra/speech/dashscope.py` 组合 `audio_codec.py` 与 `ws_protocol.py`）。
  2. 禁止 `core` / `common` / `infra` 反向依赖 `modules`，禁止 `auth` 反向依赖 `console`，禁止 `models` 反向依赖 `knowledge`；`modules/runs/engine/` 不导入 FastAPI、HTTP 路由或其他业务模块，所有业务仓储（`modules/**/*repository*.py`）禁止导入 FastAPI，运行时依赖由装配层通过上下文注入。
  3. `app/main.py` 负责应用工厂和路由挂载，`app/bootstrap.py` 装配依赖与后台维护任务，`app/worker.py` 为独立入库 Worker 入口。统一执行图由 `build_main_graph(checkpointer)` 构建。
- **模型、语音、凭证与编排约束**：
  - `app/infra/llm/` 获取模型必须显式传参，禁止隐式默认模型；启动期预热加载并输出结构化日志。
  - **严格多租户凭证隔离**：服务端禁止提供云端模型 API Key 或 `MINERU_TOKEN` 的环境变量兜底；平台密钥加密保存在 `model_catalog.platforms`，个人 MinerU Token 加密保存在 `knowledge.user_settings`。
  - **回复直出 + 回复后异步合规复核**：统一主图 `START → route_node → [chitchat | normal] → END`（`orchestrator-4`），回复实时逐 Token 直出前端直至本轮完结；完成后由后台 `PostReplyComplianceCoordinator` 异步复核并争抢检查点写锁回写，命中违规时经用户级 `GET /api/chat/events` SSE 推送 `compliance_violation` 替换卡片。
  - **双协议实时语音（LiveKit WebRTC + 全双工 WS）**：提供 LiveKit WebRTC 双通道（`GET /api/voice/webrtc/status`、`POST /api/voice/webrtc/session`，支持 `client_asr` / `client_tts`，24kHz PCM 下行音轨 + 服务端 16kHz **Silero VAD（280ms 预滚缓冲）** + **Two-Pass ASR（Zipformer 首位流式字幕 `transcript_partial` + SenseVoice 精修）** + DataChannel 信令含 `vad_state.amplitude`）与全双工二进制 WebSocket（`WS /api/voice/ws`，支持 `client_tts` 端侧合成模式）双协议；本地 GPU 系统音色提供 **CosyVoice2-0.5B（6 个音色，前 2 位专属克隆）**，并向 Android 客户端开放 SenseVoiceSmall 与流式 Zipformer 离线模型元信息及下载端点（`/api/voice/asr-model/info`、`/api/voice/asr-model/download`、`/api/voice/asr-model/streaming-zipformer/download`）。
  - 富版式文档（PDF / Office / 图片）严格使用 `mineru-open-sdk` 解析，未配置个人 MinerU Token 时明确报错。
- **防腐层（ACL）**：严禁向前端透传 LangChain / LangGraph 原始对象。

---

## 3. 前端约束（`frontend/`）

- **品牌名称**：前端可见品牌统一为 **Universal Agent**。
- **分层铁律**（由 `frontend/eslint.config.js` 的 `no-restricted-imports` 门禁强制校验）：
  1. 依赖方向：`app -> features -> (protocol, shared)`。
  2. 禁止 `shared` 反向依赖 `features` 或 `app`，禁止 `protocol` 反向依赖 `features`/`app`/`shared`；禁止 `features` 之间直接互相读写内部 Zustand store。
- **状态、性能与通信**：
  - 服务端持久数据走 TanStack Query（`app/providers.tsx` 默认 `staleTime: 30_000`，语音配置仅在设置页启用 3s `pollPending` 轮询；会话删除采用乐观更新即时切离）；实时流态与中断态走 Zustand，并由 `features/conversations/runtime/reducer.ts` 纯函数归约，`threadSyncFacade.ts` 统一封装 store 写入与 React Query 缓存失效。
  - `ChatView` 拆分为订阅消息列表的 `<ConversationStreamPane />` 与仅订阅细粒度状态的 `<ChatFooterPane />`，配合记忆化单轮组件（`ConversationTurnItem`）、稳定 `kbNameMap`、`VoiceControls` 记忆化及 `useConversationScroll` rAF 节流滚动，彻底消除流式逐 Token 全子树重渲染；`MarkdownBlock` 复用模块级插件常量与稳定 `CodePreBlock` 组件引用。
  - 语音通话通过 `protocol/voice.ts` 的 `decodeVoiceDataChannelEvent()` 收口 DataChannel 协议，经 `VoiceTransportAdapter`（`LiveKitTransportAdapter` / `ClassicSseTransportAdapter`）统一驱动单一 `voiceCallReducer` 状态机。
  - 重型依赖按需拆包：`livekit-client` 仅在开启 WebRTC 语音通话时通过 `import('livekit-client')` 动态加载；`InspectorDrawer`、`VoiceCallOverlay`、`SettingsLayout` 三个设置子页、`ConsolePage` 下的 `AnalyticsDashboard`（含 `recharts`）与各管理标签页、`AppLayout` 下的 `KnowledgeWorkspace` 均使用 `React.lazy` + `Suspense` 懒加载。
  - `src/protocol/` 按领域拆分（`api.ts`、`console.ts`、`events.ts`、`voice.ts`），**严禁使用 `any`**，字段与后端保持 `snake_case`。
  - POST-SSE 统一通过 `shared/api/sse.ts` 解析 `id` / `event` / `data`，`useChatStream.ts` 自动基于 `Last-Event-ID` 做最多 3 次弱网断线续传；长连接异步事件流统一复用 `shared/hooks/useReconnectingSse.ts`；401 自动尝试刷新会话，公开鉴权路径除外。
- **界面、字体、文案、统一表格与表单交互规范**：
  - 遵循亮色控制台矩阵视觉令牌（主色 `#1D4ED8`，画布 `#F8FAFC`），图表统一使用 **Recharts**，不引入重型 UI 组件库。
  - **字体与文案规范**：全站统一使用 `globals.css` 定义的 `--font-sans` / `--font-mono` 本地字体栈（等宽字体含中文回退，`font-mono` 输入框加 `placeholder:font-sans`）；不添加冗余说明文案、无意义标题/字数/更新时间徽章，界面可见文案句尾不加中文句号。
  - 控制台菜单包含 7 大模块：数据大屏（`/console/analytics`，顶部采用「数据概览 / 运行明细」Tab）、用户管理、角色管理、接口管理（检查按钮并行核验后端 `/health` 与线上前端构建版本）、提示词管理（`/console/prompts`）、邮箱管理、公告管理，均按 RBAC 权限表驱动动态过滤。
  - 下拉选择统一使用 `@/shared/components/ui/Select`，弹窗统一使用 `@/shared/components/ui/Dialog`，全局 Toast（Sonner）自适应宽度居中展示。
  - **统一表格规范 (`DataTable`)**：全站列表统一复用 `@/shared/components/ui/DataTable` + `ColumnFilter`（基于 `@tanstack/react-table`），默认限制最大视口高度（`max-h-[calc(100dvh-13.5rem)]`）、表头粘性固定、分页栏常驻且默认 10 条/页；搜索框按需开启，启用时仅搜索单一最常用主字段（如用户名、角色、发件邮箱、公告标题、模型名、平台名）。
  - **表单校验规范**：字段级校验错误与服务端字段冲突错误统一渲染在对应输入框下方小字（含红框与 `aria-invalid`），不堆叠在顶部横幅。
  - **响应式与移动端优先适配**：
    - 桌面端（`>= md`）右侧工作面板（`InspectorDrawer`）与聊天区共用容器、支持拖拽调节宽度并持久化，顶部为类内置浏览器多标签栏（固定不可关闭的 `SseInspectorView` + 动态可关闭的 `SourceTabView`，所有引用溯源统一在此打开）；
    - 移动端（`< md`）会话列表与右侧面板走侧滑抽屉（会话列表无冗余关闭 `×`），顶部导航右侧仅保留侧边栏图标，输入框收敛为紧凑单行自适应增高；
    - `shared/lib/visualViewport.ts` 统一适配 Chrome / Safari / Firefox 软键盘视口收缩与偏移，`useConversationScroll` 通过 `ResizeObserver` 联动消息区同步上移；控制台与设置页 `< sm` 走顶部横向滑动菜单，知识库 `< md` 走上下布局。
- **交付门禁**：每次修改前端代码后，必须确保 `make verify-frontend`（涵盖 `tsc -b`、`eslint src` 与 `vitest run`）0 errors。

---

## 4. 前后端通信契约铁律

- **RPC 风格**：所有接口统一 `/api/<模块>/<动作>`（**无 `/v1`**），**仅允许 `GET` 和 `POST`**，禁止 `PUT` / `PATCH` / `DELETE`。
- **鉴权与归属校验**：业务接口强制 JWT，注册/查重/发码/登录/健康检查公开，刷新与登出使用受保护的会话 Cookie，涉及 `thread_id` / `run_id` / `kb_id` / `doc_id` 的操作必须校验归属权。
- **契约同步**：修改接口或 SSE 事件时，按 `docs/protocol.md` → `backend/app/modules/*/schemas.py` → `frontend/src/protocol/` 顺序同步更新。

---

## 5. AI 代理零弹窗执行与发版红线

为最大限度避免终端审核弹窗并防止重复发版，所有 AI 代理在本仓库作业时必须遵守以下 6 条硬红线：

1. **仓库放持久化工作区**：克隆在会话持久化目录（如 `repo/`），禁止放 `/tmp`。
2. **改文件 100% 走内置文件工具**：严禁在 Shell 里用 `python3 << 'EOF'`、`sed -i` 或重定向改写代码、文档或 PR 正文。
3. **严格分离“本地校验”与“远端发版”**：
   - **第 1 步（纯本地只读校验，0 弹窗）**：直接执行 `make verify`（或按需执行 `make verify-backend` / `make verify-frontend`，底层统一调用 `python3 scripts/verify.py`），自动加载 `backend/.env.example`、跳过 live-Postgres 用例并跑通 `compileall` + `pytest` + `tsc -b` + `eslint src` + `vitest run`，**确认 100% 全绿**；绝不把未验证的测试和 `pr-ship` 拼在同一条命令里。
   - **第 2 步（JSON 清单协议发版，命令行零 `git` 关键字）**：先用文件工具写入仓库内已忽略的 `.agent-tmp/ship.json`（使用 `"message"`、`"base": "main"`、`"deploy": "auto"` 或指定动作、`"push": true`、`"sync_base": true`，按需开启 `"mirror_github": true` 将合并后的 `main` 镜像推送至 GitHub CI 仓库；脚本内置严格字段校验，会拦截误写 `commit_message` 等错键），再执行唯一一句 `python3 scripts/gitee_mcp.py pr-ship`（未传 `--spec-file` 时默认读取 `.agent-tmp/ship.json`）完成切分支、暂存、提交、推送、提 PR、合并至 `main`、删远端分支与同步本地 `main`。
4. **禁用高敏 Shell 写法**：禁止在命令行中读取 token 文件（`TOKEN=$(cat ...)`）、禁止把 token 拼入 URL、禁止使用 `git reset --hard`、`git branch -D`、`git push --force` 或 `rm -rf`；查看本地仓库状态统一使用 `python3 scripts/gitee_mcp.py repo-status`。
5. **单一主干 `main` 提 PR 合并**：不再维护 `dev` 分支；所有改动基于 `origin/main` 切特性分支开发，最终单次 `pr-ship` 提 PR 合并到 `main`（自动附带 `[deploy: ...]` 标签触发 Webhook 部署）。
6. **拉取外部资源一律优先国内镜像源**：凡涉及容器镜像（Docker/Podman）、Python 依赖（PyPI/pip、PyTorch CUDA）、模型权重（HuggingFace）、系统软件包（Debian APT）或前端依赖（npm）的脚本与运维命令，**必须优先使用国内镜像源并保留上游回落**（如容器镜像优先 `docker.m.daocloud.io` / `docker.1ms.run` / `mirror.ccs.tencentyun.com` 并 `tag` 为标准镜像名、PyPI 优先清华源 `pypi.tuna.tsinghua.edu.cn`、PyTorch 优先南京大学源 `mirrors.nju.edu.cn/pytorch/whl/`、HuggingFace 优先 `HF_ENDPOINT=https://hf-mirror.com`），禁止无镜像直接硬拉海外源导致国内节点超时。

---

## Agent skills & 领域文档

- **对外发布契约**：[docs/deploy-contract.md](docs/deploy-contract.md)（最小脱敏发布接口与验收契约）
- **Gitee MCP 全流程与分流标签**：[docs/agents/gitee-mcp-workflow.md](docs/agents/gitee-mcp-workflow.md)（配套脚本 `scripts/gitee_mcp.py`）
- **数据库迁移规范**：[deploy/postgres/migrations/README.md](deploy/postgres/migrations/README.md)（配套脚本 `scripts/db_migrate.py`）
