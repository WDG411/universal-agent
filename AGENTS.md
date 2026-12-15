# AGENTS.md — `agent-react`（Universal Agent 全栈一体化仓库）

本文件用于指导任意 AI 编码代理（不依赖特定账号记忆或个人技能）在 `agent-react` 仓库中遵循既定架构、工程规范、UI 规范与 Gitee MCP 发版流程。
在修改架构、接口或核心模块前，请先阅读 [docs/architecture.md](./docs/architecture.md)、[docs/architecture-design.md](./docs/architecture-design.md) 与 [docs/voice/architecture.md](./docs/voice/architecture.md)。

---

## 1. 仓库布局（全 Rust Workspace + React 19）

后端已彻底收口为单一 **Rust Cargo Workspace**（零 Python/FastAPI/LangGraph/Conda 业务运行时），编译产出 `gateway-server` 与 `voice-media` 两个独立常驻二进制，并共享 `ai-runtime` 核心库：

```text
agent-react/
├── Cargo.toml           # 全 Rust Cargo Workspace（crates/gateway-server, crates/ai-runtime, voice-media）
├── crates/
│   ├── gateway-server/  # Rust 控制面网关（:18000，MemoryMax=1536M）：Auth/RBAC、SEC-01/SEC-02、会话、模型目录、混合 RAG、控制台、Android 发版 Webhook、Redis Streams、Outbox Relay、MQ 消费者、/api/voice/* 与 /api/chat/voice-{prepare,commit}
│   └── ai-runtime/      # Rust 共享核心库：无锁 Agent Loop、语音纯对话桥接、混合 RAG（MinerU + 父子切块 + Milvus Dense/Sparse + RRF + Reranker）、RabbitMQ Workers 与标准 Rust 生态生产协议适配器
├── voice-media/         # Rust 独立 LiveKit WebRTC 语音媒体引擎（:18201，MemoryMax=3G）：src/rtc/* + SignalingBus、Silero VAD v5 + 后台流式 Paraformer + 双信号神经判停 + SenseVoiceSmall + 两阶段打断 + 持久 HTTP/2 直连 LLM + CosyVoice2 /ws/tts 双向流
├── contracts/           # OpenAPI 3.1 与 Protobuf（含 agent/v2/voice_signaling.proto）单一契约真相源
├── frontend/            # React 19 + TypeScript (strict) + Vite 8 + Tailwind CSS v4 + Zustand + TanStack Query/Table + Recharts + LiveKit Client（按需动态加载）
├── deploy/              # Docker Compose（5 大中间件，全绑定 127.0.0.1）、PostgreSQL 7-Schema 迁移（deploy/migrations/001_schema.sql）
├── docs/                # 架构蓝图（architecture.md / architecture-design.md）、语音 SSOT（voice/*）、模块文档（modules/*）、发布契约（deploy-contract.md）与代理规范（agents/）
├── scripts/             # 跨账号复用的自动化脚本：verify.py（本地只读验证）、gitee_mcp.py（发版与 GitHub 镜像同步）
└── Makefile             # 标准化只读验证目标（verify / verify-rust / verify-frontend）
```

宿主机独立推理与媒体进程（均仅绑定 `127.0.0.1`，不承载业务状态）：
- **LiveKit SFU**（`agent-react-livekit.service`）：`127.0.0.1:7880`（HTTP/WS，经 Host Caddy `/livekit/*` 暴露）、`7881`（TCP）、`50000-50100/udp`（WebRTC 媒体）。
- **双信号神经判停**（`agent-turn-detector.service`）：`127.0.0.1:18202`（`MemoryMax=1536M`），Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl。
- **CosyVoice2-0.5B GPU TTS**（`cosyvoice-tts.service`）：`127.0.0.1:19880`（`MemoryMax=8G`，`COSYVOICE_TOKEN_HOP_LEN=25`），提供 `/ws/tts` 双向流与 `/tts` 试听/预热。

---

## 2. 后端约束（Rust Workspace：`crates/` + `voice-media/`）

- **Rust 工具链、生态依赖与单文件行数红线**：
  - 对齐 Cargo Workspace 稳定版 Rust 工具链，正常使用标准 Rust 生态 crate（`tokio`、`reqwest`、`serde`/`serde_json`、`r2d2_postgres`、`redis`、`lapin` 等），不设“零外部依赖”或旧版 `rustc` 限制。
  - **单文件行数红线**：单个源码文件严格控制在 `<= 650` 行以内，按领域与职责模块化拆分。
- **持久化、逻辑外键与 5 大中间件**：
  - 固定 5 大基础设施中间件：**PostgreSQL 16**（7 个业务 Schema：`identity`、`conversation`、`knowledge`、`model_catalog`、`memory`、`system`、`infra`，基线见 `deploy/migrations/001_schema.sql`，另支持 Rust 原生 `checkpoint.checkpoints` 状态快照表）、**Redis 7**（统一 Redis Streams 断线续传 `Last-Event-ID` + 热缓存 + ZSET 滑动窗口限流 + `Idempotency-Key`）、**MinIO**（原始文档、解析检查点、克隆音色参考音频与声纹特征）、**Milvus**（默认仅服务文字聊天知识库混合检索与长期记忆，不进入默认语音热路径）、**RabbitMQ**（Transactional Outbox + 三级阶梯延迟重试 `10s/60s/300s` + DLQ + 租约幂等消费）。
  - **全库逻辑外键红线**：全库 SQL 严禁声明物理 `FOREIGN KEY` / `REFERENCES` 约束，所有实体关联一致性与级联清理必须通过应用层事务 + PostgreSQL Transactional Outbox + RabbitMQ `q.resource.cleanup` 显式保障。
  - **严禁定时轮询健康检查**：`deploy/docker-compose.yml` 严禁为容器配置定时 `healthcheck`，亦不得在业务或运维侧引入任何周期性轮询探活任务；`/health` 与 `/health/ready` 仅用于发布验收与人工按需排障。
- **安全与加密契约（SEC-01 / SEC-02）**：
  - 应用主密钥统一收口为 `APP_SECRET_KEY`（绝不在文档或代码中使用明文密钥或真实宿主机用户名）。
  - **SEC-01**：用户密码采用 `AES-256-GCM` 可逆认证加密落库并记录 `password_key_version`，支持密钥平滑轮换以及管理员控制台查看与协助重置。
  - **SEC-02**：敏感凭据与管理员密码查看接口一律强制 Fail-Closed `X-Client-Pubkey` 混合信封加密（`RSA-OAEP-2048/SHA-256 + AES-256-GCM`，`enc:v1:`），客户端本地解密展示；严禁在服务端提供云端模型 API Key 或 `MINERU_TOKEN` 的环境变量兜底。
  - 出站用户自定义地址强制经 `gateway-server/src/infra/ssrf` 防 SSRF 校验。
- **实时语音红线（`voice-media` + `gateway-server`）**：
  - `agent-react-gateway.service`（`:18000`）与 `agent-react-voice-media.service`（`:18201`）在 systemd 层面不互相绑定，网关发版不中断在线通话。
  - **语音 RAG 默认关闭（运行时/会话配置）**：`VOICE_RAG_ENABLED` 默认为 `false`（运行时/会话级配置，非编译期写死断言），默认语音路径走 `voice_fast`（`force_disable_thinking=true`，`chitchat` 角色绑定），保持零 RAG 检索、零长期记忆注入与零工具调用开销。
  - **ASR 与判停**：Silero VAD v5 + 后台流式 **Paraformer**（仅辅助判停与打断确认，**不向前端推送 `transcript_partial`**）+ `agent-turn-detector.service`（`:18202`，160ms 超时回退启发式）+ SenseVoiceSmall 句尾精修 + `UtteranceFilter` 滤噪。
  - **TTS 与零静默回退**：CosyVoice2（`:19880`，2 个本地克隆音色 `/ws/tts` 双向流）+ 3 个 Edge-TTS 音色；所选音色或后端失败必须显式报错，**严禁静默跨音色/跨引擎回退**。
  - **协议同步**：修改语音信令或控制面接口时，同步更新 `contracts/proto/agent/v2/voice_signaling.proto`、`voice-media/src/signaling.rs`、`frontend/src/protocol/voice.ts` 与 `docs/voice/protocol.md`。

---

## 3. 前端约束（`frontend/`）

- **品牌名称**：前端可见品牌统一为 **Universal Agent**。
- **分层铁律**（由 `frontend/eslint.config.js` 的 `no-restricted-imports` 门禁强制校验）：
  1. 依赖方向：`app -> features -> (protocol, shared)`。
  2. 禁止 `shared` 反向依赖 `features` 或 `app`，禁止 `protocol` 反向依赖 `features`/`app`/`shared`；禁止 `features` 之间直接互相读写内部 Zustand store。
- **状态、性能与通信**：
  - 服务端持久数据走 TanStack Query（`staleTime: 30_000`）；实时流态与中断态走 Zustand，纯函数归约。
  - 语音通话通过 `protocol/voice.ts` 收口 11 下行 + 4 上行 DataChannel 协议，经 `voiceCallReducer.ts`（Web/Android 同构 9 态 FSM）与 `voiceTurnGate.ts`（防打断串帧）驱动，服务端 `VadState` 为唯一 `userSpeaking` 真相源。
  - 重型依赖按需拆包：`livekit-client` 动态加载，`InspectorDrawer`、`VoiceCallOverlay`、`SettingsLayout`、`ConsolePage` 下的 `AnalyticsDashboard`（含 `recharts`）与 `KnowledgeWorkspace` 均使用 `React.lazy` + `Suspense` 懒加载。
  - `src/protocol/` 按领域拆分，**严禁使用 `any`**，字段与后端保持 `snake_case`。
  - POST-SSE 统一通过 `shared/api/sse.ts` 解析，支持 `Last-Event-ID` 弱网断线续传。
- **客户端样式与交互规范**：
  - 视觉令牌、配色、排版、标点与组件细节归属各客户端自身文档（Web 端见 `frontend/` 文档，Android 端见移动端仓库文档），不在根级 `AGENTS.md` 中硬编码 Web 专属样式细则。
- **交付门禁**：每次修改前端代码后，必须确保 `tsc -b`、`eslint src` 与 `vitest run` 0 errors。

---

## 4. 前后端通信契约铁律

- **API 风格**：对外业务接口统一 `/api/...`（**无 `/v1`**），允许使用标准 REST HTTP 方法（`GET`、`POST`、`PUT`、`PATCH`、`DELETE`），同时保留既有移动端兼容路由（详见 `docs/architecture-design.md` 第 5.2 节）。
- **鉴权与归属校验**：业务接口强制 JWT，注册/查重/发码/登录/健康检查公开，涉及 `thread_id` / `run_id` / `kb_id` / `doc_id` 的操作必须校验归属权；内部服务接口（`:18201`、`/api/chat/voice-{prepare,commit}`）强制 `X-Internal-Secret`。

---

## 5. 开发校验与发版规范

1. **仓库放持久化工作区**：禁止放在 `/tmp` 等临时目录。
2. **沙箱校验 + 云端构建（重型业务禁止在 Dell 编译）**：常规重型业务构建（全量 Rust Workspace、前端生产构建等）禁止在 Dell 生产宿主机（`debian-g15`）直接执行，变更合并前须在独立沙箱环境运行 `make verify`（底层调用 `python3 scripts/verify.py all`，涵盖契约校验、`cargo test --workspace` 与前端 `tsc -b` + `eslint` + `vitest run`），全绿后再推送合入并由 GitHub Actions 统一构建发版；仅允许在 Dell 执行轻量编译或必须依赖本机硬件/CUDA 环境的构建（如本机 TensorRT `.plan` 引擎）。
3. **单一主干 `main` 提 PR 合并**：所有改动基于 `origin/main` 切特性分支开发，通过 PR 审核后合并至 `main`；可使用标准 `git` 命令配合 Gitee MCP，或按需使用 `scripts/gitee_mcp.py` 辅助发版。
4. **凭据与破坏性操作防护**：禁止在命令行或 URL 中拼接/回显明文 token；避免未经确认执行 `git reset --hard`、`git branch -D`、`git push --force`、`rm -rf` 等破坏性操作。
5. **拉取外部资源优先国内镜像源**：容器镜像、PyPI/PyTorch、HuggingFace（`HF_ENDPOINT=https://hf-mirror.com`）、Debian APT、npm 与 Rust crates.io 均优先国内镜像源并保留上游回落。

---

## 6. 领域文档索引

- **总架构文档**：[docs/architecture.md](docs/architecture.md) · [docs/architecture-design.md](docs/architecture-design.md)
- **实时语音 SSOT**：[docs/voice/architecture.md](docs/voice/architecture.md) · [docs/voice/state-machine.md](docs/voice/state-machine.md) · [docs/voice/protocol.md](docs/voice/protocol.md)
- **模块设计文档**：[docs/modules/README.md](docs/modules/README.md)
- **对外发布契约**：[docs/deploy-contract.md](docs/deploy-contract.md)
- **Gitee MCP 全流程**：[docs/agents/gitee-mcp-workflow.md](docs/agents/gitee-mcp-workflow.md)
