# agent-react 架构与工程规范

项目是通用 Agent 工作台。核心链路包括自动编排、实时逐 Token 流式直出与回复后后台异步合规审核回写、工具调用、持久化检查点、HITL、可回看的执行过程、LiveKit WebRTC 双通道 + 全双工 24kHz PCM WebSocket 与单连接 SSE 语音对话（含服务端 Silero VAD 280ms 预滚、Two-Pass ASR、CosyVoice2-0.5B、端侧 `client_asr` / `client_tts`、双层 Barge-in 与多引擎个人音色）、按文档独立向量化的多集合知识检索、RBAC 系统管理控制台与数据大屏，以及 Android 原生客户端离线 Zipformer / SenseVoiceSmall 模型分发与实时发版推送。后端与前端在同一仓库，接口以 [协议文档](protocol.md) 为准，发布验收接口见 [对外发布契约](deploy-contract.md)。

## 后端

```text
backend/app/
├── main.py                  # 应用工厂（proxy_headers=True, forwarded_allow_ips="127.0.0.1"）、路由挂载、/health 与 /health/ready 探针
├── bootstrap.py             # 应用生命周期与依赖装配（含 PgNotificationMux 单连接多通道监听、AndroidReleaseHub Pub/Sub、后台维护、指标刷盘与语音模型非阻塞预热）
├── worker.py                # 独立入库 Worker 进程入口与优雅停机
├── http.py                  # 请求日志、错误映射、CORS（暴露 X-Voice-Speed-Applied 与 X-Request-ID）
├── core/                    # 配置（统一 APP_SECRET_KEY + MinioSettings / VoiceSettings / LiveKitSettings / RAGSettings）、日志、错误、安全与加解密原语（crypto.py）
├── common/                  # 可跨模块复用的类型与精简解耦的默认系统提示词元数据（prompts.py）
├── infra/                   # PostgreSQL（含统一 LISTEN/NOTIFY `pg_listener.py`：`PgListenLoop` / `PgNotificationMux`）、RabbitMQ 事务性发件箱与事件总线（`mq/{topology,models,outbox,broker,consumer,handlers}.py`）、MinIO 对象存储（object_storage.py）、system_models/system_settings、Checkpoint、事件循环安全 Redis、限流/幂等、指标采集、发信邮箱池、Milvus（有界 LRU 客户端缓存 `MAX_CACHED_STORES=32`）、LLM（strategies + factory + registry + rerank `Reranker` Protocol）、model_quota 与语音（speech/archive_manager + onnx_package + package_registry + pcm_decoder + providers/{base,edge_tts,sherpa_onnx,gptsovits,dashscope_tts,local_cosyvoice} + audio_codec + ws_protocol + dashscope）
└── modules/
    ├── auth/                # 账户、用户名/邮箱双模式登录、实时查重、邮箱验证码注册、JWT、可撤销会话、刷新轮换与 RBAC 权限
    ├── app_updates/         # Android 原生客户端发版路由（router.py）+ 领域服务与跨实例 Redis Pub/Sub 广播中心（service.py：`AndroidReleaseService` / `AndroidReleaseHub` + 领域异常）
    ├── console/             # 系统管理控制台（routers/* 拆分路由 + service.py 门面 + 6 子域服务 + users/roles/content 拆分页仓储 + analytics/*）
    ├── conversations/       # 会话元数据、归属、标题、置顶（pinned_at）与删除
    ├── runs/                # 执行校验、尝试记录、Redis Streams 断线续传缓冲、PostReplyComplianceCoordinator、ThreadEventBus（/api/chat/events）与 SSE API
    │   └── engine/          # LangGraph 主图、按知识库动态裁剪工具的 workflows、模型策略、StreamingComplianceMonitor、checkpoint_writer、事件翻译与历史适配
    ├── voice/               # 语音领域编排（service.py）、统一流式语音管线（pipeline.py `VoiceTurnPipeline`）、LiveKit WebRTC 双通道与 Silero VAD 280ms 预滚 + Two-Pass ASR（webrtc_session.py）、单连接 SSE（chat_stream.py）、全双工二进制 WS（ws_stream.py，支持 client_tts）、语义打断（barge_in.py）、端侧 Zipformer / SenseVoice 模型分发（/asr-model/*）与音色包 LRU 缓存（package_store.py + garbage_collector.py）
    ├── knowledge/           # 知识库门面（service.py）+ document_service.py + vector_cleanup.py + model_reference_guard.py（向 models 注册插件）+ mq_handlers.py
    │   ├── ingestion/       # 分块建议、MinerU 解析、parse 后 LLM 修复优化（repairer.py / document_repair）、分块、队列消费
    │   └── retrieval/       # 查询扩展、按文档向量模型动态聚合的多集合召回、RRF 融合与重排（面向 Reranker Protocol 解耦）
    └── models/              # 模型目录门面（service.py）+ reference_guard.py（ModelReferenceGuard 插件协议与注册表）+ bailian_service.py + bailian_catalog.py + speech_service.py + catalog_sync 运行时同步器
```

- HTTP 路由负责鉴权、输入验证和响应编码。业务服务协调仓储与能力；复杂模块按深度模块（Deep Module）原则收口接口并拆分子域：
  - `console/router.py` 拆分为 `routers/{deps,users_router,roles_router,content_router,mail_router}.py`，`console/service.py` 组合 6 个子域服务，`console/analytics.py` 拆出 `analytics_metrics.py` 与 `analytics_schemas.py`；
  - `models/reference_guard.py` 提供 `ModelReferenceGuard` 插件协议与注册表（`register_model_reference_guard` / `register_model_reindex_hook`），`knowledge/model_reference_guard.py` 在知识库模块加载时反向注册引用守卫与向量重建钩子，彻底消除 `models <-> knowledge` 循环依赖（由 `test_internal_imports.py` 静态门禁守护）；`models/service.py` 组合插件守卫、`bailian_service.py` 与 `speech_service.py`；API 进程在 `bootstrap.py` 中通过 `infra/pg_listener.py` 的 **`PgNotificationMux` 单连接多通道复用**（替代 3 条独立 `PgListenLoop` 连接）统一监听 `model_catalog_changed`、`auth_session_revoked` 与 `knowledge_ingestion_changed`（支持指数退避重连、断连健康标记与停机统一关闭）；
  - `infra/llm/strategies.py` 采用 Strategy + Registry + Template Method 对接四大平台官方包，`infra/llm/rerank.py` 提供 `Reranker` Protocol 抽象以解耦检索层与具体重排厂商实现（`DashScopeReranker` 等），`infra/model_quota.py` 负责调用额度消耗累加及百炼 403 `AllocationQuota.FreeTierOnly` 即时熔断标记；`infra/milvus.py` 为进程内向量库客户端缓存 `_stores` 施加有界 LRU 上限（`MAX_CACHED_STORES = 32`）并在淘汰时安全关闭 gRPC 连接，防止模型换代或轮换 API Key 导致的客户端泄漏；
  - `knowledge/service.py` 组合 `document_service.py` 与 `vector_cleanup.py`；上传原始文件与解析断点（`_checkpoints/{doc_id}/`）均存 MinIO 独立业务桶（`infra/object_storage.py`，PG `documents.storage_path` 记录 `minio://{bucket}/{user_id}/{kb_id}/{doc_id}{ext}`，兼容存量本地路径），知识库实现零本地磁盘持久化；`ParentChunkRepository.fetch_scoped_configs` 按范围内已启用就绪文档的实际向量模型动态聚合，采用确定性多库配置合并（`_merge_scoped_configs`）并执行多集合 RRF 融合检索；
  - `infra/speech/` 与 `modules/voice/` 采用策略、管线与存储分离设计：
    - `voice/pipeline.py`（`VoiceTurnPipeline`）统一承载「ASR 转写 / 预转写文本 → `voice_graph` 单跳生成 → 流式断句（`SentenceSplitter`）→ 并发有序 TTS（支持 `client_tts` 跳过服务端合成仅推字幕）→ 合规级联取消」核心闭环，通过 `VoiceTransportAdapter` Protocol 分别适配 LiveKit WebRTC（`voice/webrtc_session.py`）、全双工二进制 WebSocket（`voice/ws_stream.py`）与单连接 SSE（`voice/chat_stream.py`）；
    - `voice/webrtc_session.py` 接入自托管 LiveKit SFU（支持 `client_asr` 端侧识别直传与 `client_tts` 端侧合成）：下行发布 24kHz PCM 音频轨（经 WebRTC Opus 传输并复用客户端原生 AEC/NS/AGC），上行对 16kHz 音频帧执行 **Silero VAD（280ms 预滚缓冲）+ Two-Pass ASR（流式 Zipformer 首位实时输出 `transcript_partial` + 句末 SenseVoice 精修最终 `transcript`）**，并通过可靠 DataChannel 交换 `session_ready` / `turn_start` / `vad_state`（含 `amplitude`） / `transcript_partial` / `transcript` / `token` / `audio_abort` / `done` / `error` / `pong` 控制信令；
    - `infra/speech/pcm_decoder.py`（`StreamingPcmDecoder`）将上游 MP3/WAV 流增量解码为 24kHz 单声道 16-bit PCM 二进制帧（`stream_pcm=true`），供 WebSocket 与 LiveKit 客户端实现极低首帧延迟播放；
    - **Two-Pass ASR 与离线模型分发**：流式 **Zipformer** 排在首位提供实时中间字幕，句末由内置离线 CPU `SenseVoiceSmall` 执行精修；`archive_manager.py` 优先从 MinIO（`voice-models/system/`）拉取模型权重，缺失时单飞下载（`hf-mirror.com` / GitHub）并自动回写归档至 MinIO，本地缓存至 XDG 目录，并通过 `GET /api/voice/asr-model/info`、`GET /api/voice/asr-model/download` 与 `GET /api/voice/asr-model/streaming-zipformer/download` 向 Android 客户端分发离线模型包；
    - **CosyVoice2-0.5B 与 Edge TTS 系统音色**：本地 GPU **CosyVoice2-0.5B** 提供 6 个音色（前 2 位为专属克隆音色）；`providers/edge_tts.py` 提供 3 个免费微软神经系统音色（`Xiaoxiao` 晓晓、`Yunxi` 云希、`HiuMaan` 晓曼·粤语），系统音色不混入用户付费 API 模型，且不做跨音色静默降级；
    - `package_registry.py`（OCP 策略注册表）自动识别用户上传的自有 **Piper ONNX** 与 **GPT-SoVITS** 音色压缩包（含 Zip Bomb / Zip Slip 防护），`modules/voice/package_store.py`（`VoicePackageStore`）封装流式上传至 MinIO `voice-models` 桶、临时目录（`VOICE_STORAGE_DIR/tmp`，避开 `/tmp` tmpfs）、按需解压至默认 XDG 缓存目录（`$XDG_CACHE_HOME/agent-react/voice`，默认 `~/.cache/agent-react/voice`）与 `VOICE_CACHE_MAX_BYTES`（默认 2 GiB）按 mtime LRU 淘汰，删除音色时同步清理 `_extract_locks` 防止锁字典泄漏；`GET /voice/config` 查询 `pending` 音色状态走无锁只读查询并通过 `asyncio.gather` + 5s 超时并发探测 DashScope；`garbage_collector.py` 豁免 `system/` 前缀；
    - `providers/gptsovits.py` 对接多端点 `api_v2.py` 推理服务（同引擎多端点切换 + 30s 短时熔断，全部不可达时直接明确报错）；全链路（CosyVoice2-0.5B / Edge / Piper ONNX / GPT-SoVITS / DashScope CosyVoice & Sambert）统一透传语速参数，并下发 `X-Voice-Speed-Applied: server` 响应头；
  - `modules/app_updates/` 拆分 `router.py` 与 `service.py`（`AndroidReleaseService` / `AndroidReleaseHub` + `DeploySecretUnconfiguredError` / `WebhookSecretInvalidError` 领域异常），接收 GitHub Actions 构建完成 Webhook（校验 `X-Webhook-Secret` 与受信任 GitHub HTTPS APK 域名），写入 Redis（30 天 TTL 兜底重启）并通过 **Redis Pub/Sub 通道（`app:android_release:updated`）跨实例广播**（由 `bootstrap.py` 挂载 `start()`/`stop()` 生命周期），各副本收到更新事件后刷新本地 `self._latest` 并唤醒本进程 `/api/app/android-release/events` SSE 订阅者，未建连监听时回源 Redis 避免返回陈旧内存快照；
  - **RabbitMQ 生产级异步事件总线与事务性发件箱（`backend/app/infra/mq/`）**：由 `RABBITMQ_ENABLED` 开关控制（关闭时保持同步/本地无缝回退）；
    - **发布/消费隔离与流控**：发布侧与消费侧采用独立 AMQP 连接与信道分离，避免流控背压相互阻塞；各业务队列支持独立 `prefetch_count` 限流；
    - **拓扑可靠性与毒丸防护**：主业务交换机 `agent.events` 配置 Alternate Exchange 捕获未路由消息，配合三级阶梯延迟重试队列（`agent.retry`：`10s -> 60s -> 300s`）+ 死信队列（`agent.dlx` → `agent.dlq`）及毒丸消息识别（JSON/格式不可解析或超最大重试直接转入 DLQ 防死循环）；
    - **Transactional Outbox 与租约幂等**：`OutboxRelay` 基于 `infra.outbox_events.locked_until` 租约与 `FOR UPDATE SKIP LOCKED` 防止多副本重复投递；`IdempotentEventDispatcher` 基于 `infra.consumed_events` 复合主键 `(consumer, event_key)` 与 `status` / `lease_until` 实现多消费者隔离与崩溃接管；
    - **高 ROI 业务管线闭环**：
      1. `resource.cleanup.requested`：删文档、删知识库、控制台删号（`ConsoleUsersRepository.delete_user`）与删除自有音色（`VoiceService.delete`）均在业务删库同事务内写入 Outbox，统一由 Worker 异步清理 Milvus 向量与 MinIO 对象/前缀（HTTP 链路零同步阻塞，非 MQ 模式保留安全回退）；
      2. `knowledge.ingest.requested`：仅在确认入库（`queue_document`）与向量模型变更重建（`queue_reindex_for_model`）同事务写入 Outbox（移除 `upload_document` 仅上传态的无效事件），由 `modules/knowledge/mq_handlers.py` 唤醒或按 `job_id`/`job_ids` 驱动入库 Worker；
      3. `chat.compliance.check`：回复直出完结后由合规审核 Worker 消费执行异步复核，命中违规时经检查点写锁回写并通过 `ThreadEventBus` 推送替换事件至前端。
- **依赖方向严格单向且由静态 AST 测试强制门禁**（`backend/tests/test_internal_imports.py` 的 `test_layer_dependency_boundaries`）：
  - `modules -> (core, common, infra)`，禁止 `core`/`common`/`infra` 反向依赖 `modules`，禁止 `auth` 反向依赖 `console`，禁止 `models` 反向依赖 `knowledge`；
  - `modules/runs/engine/` 禁止依赖 `fastapi` 或其他业务模块，所有业务仓储（`modules/**/*repository*.py`）禁止依赖 `fastapi`；
  - `system` schema ORM 模型与 `is_registration_enabled` / `get_system_prompt_overrides` 查询下沉在 `app/infra/system_models.py` 与 `app/infra/system_settings.py`。
- **统一主密钥、可逆口令存储架构决策（SEC-01）与 Fail-Closed 端到端密文传输（SEC-02）**：
  - 应用主密钥统一配置为 `APP_SECRET_KEY`（生产环境强制要求长度 ≥ 32 字符且拒绝占位符），JWT 签名算法限定为 `HS256 / HS384 / HS512`，JWT 签名、用户密码（`AES-256-GCM`）与敏感凭据存库（`Fernet`）均从同一主密钥按用途派生；
  - **显式架构决策（SEC-01）**：本项目明确保留 `identity.users.password_hash` 的**可逆 `AES-256-GCM` 密文存储**（而非单向哈希），以满足管理员控制台查看与协助重置用户密码的产品需求。为降低传输面泄露风险，所有返回敏感凭据的 HTTP 接口（控制台用户密码、SMTP 密码、模型平台 API Key、个人 MinerU Token）统一采用 **Fail-Closed `X-Client-Pubkey` 混合信封加密**（`RSA-OAEP-2048/SHA-256 + AES-256-GCM`，格式 `enc:v1:...`）：客户端携带合法公钥时返回信封密文并由前端 `shared/lib/secretTransport.ts` 本地解密；未携带 `X-Client-Pubkey` 时一律返回 `null`（绝不回退明文，同时兼容无需查看明文凭据的客户端）；携带格式错误或不足 2048 位的公钥时直接返回 `400 INVALID_CLIENT_PUBKEY`。
- **就绪探针与代理边界**：`GET /health` 保留轻量存活返回，`GET /health/ready` 并发实测 PostgreSQL、Redis、MinIO 与 Milvus，任一故障返回 `503` 并逐项标明异常；`uvicorn.run` 显式配置 `proxy_headers=True` 与 `forwarded_allow_ips="127.0.0.1"` 以安全还原代理客户端 IP。
- **回复直出完结 + 后台异步合规审核回写**：`modules/runs/engine` 适配 LangGraph，未启用知识库（`kb_ids` 为空）时动态裁剪检索工具；主图单向无环链路 `START → route_node → [chitchat | normal] → END`，流式回复不再被合规节点阻塞，逐 Token 直出直至 `done` 完结；随后由 `PostReplyComplianceCoordinator` 派发后台异步审核任务（或投递至 RabbitMQ `chat.compliance.check` 合规审核 Worker 闭环，构建多轮上下文 + 工具输出交由 `StreamingComplianceMonitor.review_completed_turn` 复核），完成后争抢 `RunGate` 检查点写锁（`make_run_gate_write_lock`）将审核结果回写至 LangGraph Checkpoint；若命中违规，通过用户级 `ThreadEventBus`（`GET /api/chat/events`）实时推送 `compliance_violation` 替换事件至前端，将对应消息无缝替换为合规告警卡片。
- PostgreSQL 包含 **7 个 Schema**（`identity`、`conversation`、`model_catalog`、`knowledge`、`system`、`infra`、`checkpoint`），全库统一遵循逻辑外键规范并由 `test_db_orm_alignment.py` 门禁守护；Redis 客户端绑定当前事件循环防止跨 loop 复用失效连接，故障时静默降级回源 PostgreSQL。

## 前端

```text
frontend/src/
├── app/                     # 登录守卫、路由（router.tsx 对 ConsolePage 与 SettingsLayout 懒加载拆包）、AppLayout（对 KnowledgeWorkspace 懒加载拆包）、SettingsLayout（三个设置子页 React.lazy 懒加载）、Providers（全局默认 staleTime: 30_000、居中 Toast 与全局版本更新提示）与会话清理
├── assets/                  # 静态资源
├── features/
│   ├── auth/                # 登录/注册（支持用户名或邮箱登录、实时查重、邮箱验证码倒计时）、会话状态与 RBAC 权限判定
│   ├── console/             # 管理员控制台（ConsolePage 对 AnalyticsDashboard/recharts 及各管理标签页懒加载拆包、useCrudEditor + useActionToast 通用 CRUD 状态机、analytics/* 数据大屏、用户/角色/接口/提示词/邮箱池/公告管理）
│   ├── conversations/
│   │   ├── runtime/         # SSE 生命周期（含 Last-Event-ID 断线续传）、状态归约、threadSyncFacade 统一 store 写入与缓存失效门面
│   │   ├── components/      # ChatView（拆分 ConversationStreamPane 与细粒度订阅 ChatFooterPane 隔离逐 Token 重渲染）、置顶会话排序、记忆化单轮历史、稳定代码块 MarkdownBlock、rAF 节流滚动同步、紧凑单行输入控件与账号菜单
│   │   ├── execution/       # 运行过程与工具展示
│   │   ├── hitl/            # 人工输入和决策卡片
│   │   └── voice/           # VoiceTransportAdapter（LiveKitTransportAdapter / ClassicSseTransportAdapter）统一驱动单一 voiceCallReducer 状态机、VoiceControls 记忆化 + VoiceCallOverlay 懒加载、无 React 依赖有序音频帧播放器（AudioFrameQueuePlayer）、统一 Select 个人音色管理（VoiceProfileList）与自有音色包导入导出
│   ├── diagnostics/         # 多标签侧边工作面板（InspectorDrawer 按需 React.lazy 懒加载，SseInspectorView + SourceTabView）
│   ├── knowledge/           # 知识库工作区、纯计算模型选项解析（hooks/useKnowledgeModelOptions.ts）、KnowledgeChunkSettingsForm 分块配置与 MinerU 设置页
│   └── models/              # 模型控制台、免费额度追踪展示与领域内自动选型
├── protocol/                # 按业务域拆分的强类型 DTO（auth.ts / conversations.ts / models.ts / knowledge.ts / console.ts / voice.ts + api.ts Barrel 兼容重导出 + events.ts / voice.ts 穷尽式 SSE 与 DataChannel 解码器）
├── shared/                  # 统一 401 刷新与跨标签守卫（api/token.ts + api/http.ts + api/error.ts）、共享 JSON/FormData SSE 流读取器（api/sse.ts）、通用指数退避重连 SSE Hook（hooks/useReconnectingSse.ts）、通用剪贴板 Hook（hooks/useClipboardCopy.ts）、端到端密文解密与统一密文字段状态（lib/secretTransport.ts + hooks/useTransportSecretField.ts）、移动端视口同步、版本轮询与共享 UI 基元
└── styles/                  # Tailwind v4 入口与全局排版/Markdown 样式
```

- 前端分层依赖由 `frontend/eslint.config.js` 的 `no-restricted-imports` 门禁守护（禁止 `shared -> features|app`、`protocol -> features|app|shared` 以及跨 `feature` 直接导入内部 Zustand `store`）；纯计算与协议解码模块配套 Vitest 单元测试；修改前端时确保 `make verify-frontend`（`npx tsc -b`、`npx eslint src` 与 `npm test -- --run`）全部 0 errors 通过。
