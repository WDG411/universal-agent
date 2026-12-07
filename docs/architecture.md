# agent-react 架构与工程规范

项目是通用 Agent 工作台。核心链路包括自动编排、实时逐 Token 流式输出与全链路并行合规拦截、工具调用、持久化检查点、HITL、可回看的执行过程、免费本地与云端混合语音对话、按文档独立向量化的多集合知识检索，以及 RBAC 系统管理控制台与数据大屏。后端与前端在同一仓库，接口以 [协议文档](protocol.md) 为准，发布验收接口见 [对外发布契约](deploy-contract.md)。

## 后端

```text
backend/app/
├── main.py                  # 应用工厂、路由挂载和启动入口
├── bootstrap.py             # 应用生命周期与依赖装配（含后台维护、指标刷盘与本地语音模型非阻塞预热）
├── worker.py                # 独立入库 Worker 进程入口与优雅停机
├── http.py                  # 请求日志、错误映射、CORS
├── core/                    # 配置（含 MinioSettings / VoiceSettings / RAGSettings）、日志、错误、安全与共享加解密原语（crypto.py）
├── common/                  # 可跨模块复用的类型与精简解耦的默认系统提示词元数据（prompts.py）
├── infra/                   # PostgreSQL、MinIO 对象存储（object_storage.py）、system_models/system_settings、Checkpoint、Redis、限流/幂等、指标采集、发信邮箱池、Milvus、LLM（strategies + factory + registry）、model_quota 与语音（speech/local + audio_codec + ws_protocol + dashscope）
└── modules/
    ├── auth/                # 账户、实时查重、邮箱验证码注册、JWT、可撤销会话、刷新轮换与 RBAC 权限
    ├── console/             # 系统管理控制台（service.py 门面 + 6 子域服务 + users/roles/content 拆分页仓储 + analytics / analytics_metrics / analytics_schemas）
    ├── conversations/       # 会话元数据、归属、标题、删除
    ├── runs/                # 执行校验、尝试记录、Redis Streams 断线续传缓冲和 SSE API
    │   └── engine/          # LangGraph 主图、按知识库动态裁剪工具的 workflows、模型策略、StreamingComplianceMonitor、checkpoint_writer、事件翻译与历史适配
    ├── voice/               # 语音转写、免费内置/离线兜底播报、自有 ONNX 音色导入导出与云端复刻管理
    ├── knowledge/           # 知识库门面（service.py）+ document_service.py + vector_cleanup.py
    │   ├── ingestion/       # 分块建议、MinerU 解析、parse 后 LLM 修复优化（repairer.py / document_repair）、分块、队列消费
    │   └── retrieval/       # 查询扩展、按文档向量模型动态聚合的多集合召回、RRF 融合与重排
    └── models/              # 模型目录门面（service.py）+ bailian_service.py + bailian_catalog.py + speech_service.py + catalog_sync 运行时同步器
```

- HTTP 路由负责鉴权、输入验证和响应编码。业务服务协调仓储与能力；复杂模块按单一职责（SRP）拆分子域并以 Facade 对外暴露稳定入口：
  - `console/service.py` 组合 6 个子域服务（用户、角色、受控接口、系统提示词、公告、发信邮箱池），`console/analytics.py` 拆出 `analytics_metrics.py` 与 `analytics_schemas.py`；
  - `models/service.py` 组合 `bailian_service.py`（131 个百炼免费额度模型全量去重导入、限流定价同步与有效期计算）与 `speech_service.py`（含额度透出），`models/catalog_sync.py` 独立负责运行时 `ModelRegistry` 快照构建与 `LISTEN/NOTIFY` 失效同步；删除模型与平台采用两步确认，`force=true` 时在同一事务内清理职责绑定、知识库重排引用、关联入库任务与本地音色记录后再删除；
  - `infra/llm/strategies.py` 采用 Strategy + Registry + Template Method 模式对接四大平台官方包（`langchain-ollama` / `langchain-openai` / `langchain-deepseek` / `langchain-qwq`），`ModelFactory` 统一委派至平台策略对象；`infra/model_quota.py` 负责调用额度消耗累加及百炼 403 `AllocationQuota.FreeTierOnly` 即时熔断标记；
  - `knowledge/service.py` 组合 `document_service.py` 与 `vector_cleanup.py`；建库为纯容器操作，不读取模型目录也不自动填入任何模型；上传原始文件存 MinIO 独立业务桶（`infra/object_storage.py`，PG `documents.storage_path` 记录 `minio://{bucket}/{user_id}/{kb_id}/{doc_id}{ext}`，同时兼容存量本地路径，Worker 按需拉取至临时目录解析并自动清理）；向量模型下沉至单文档确认入库/重试阶段记录于 `ingestion_jobs.embedding_model`；`ParentChunkRepository.fetch_scoped_configs` 按范围内已启用就绪文档的实际向量模型动态聚合，支持同一知识库内多向量模型并存并自动多集合 RRF 融合检索；
  - `infra/speech/local.py` 通过统一 `_ModelArchiveManager` 管理 `SenseVoiceSmall`（离线 CPU 语音识别）与 `zh_CN-huayan-medium`（纯离线中文兜底 TTS）的单飞国内镜像直拉（`hf-mirror.com` 文件树优先、GitHub 回退）、原子落盘与按需后台重试，并在 `bootstrap.py` 启动时后台非阻塞预热；依赖锁定 `sherpa-onnx>=1.10.0,<2.0.0` 以保留 Piper 中文 VITS 所需的内置 `espeak-ng` 前端；支持 `edge-tts` 免费播报（异常时自动无缝降级到本地离线 ONNX）、自有 Piper `.onnx` 音色包安全导入/导出（防 Zip Slip）以及全链路语速调节（0.8×~1.4×）；`infra/speech/dashscope.py` 保留云端扩展能力。
- **依赖方向严格单向且由静态 AST 测试强制门禁**（`backend/tests/test_internal_imports.py` 的 `test_layer_dependency_boundaries`）：
  - `modules -> (core, common, infra)`，禁止 `core`/`common`/`infra` 反向依赖 `modules`，禁止 `auth` 反向依赖 `console`；
  - `modules/runs/engine/` 禁止依赖 `fastapi` 或其他业务模块，所有业务仓储（`modules/**/*repository*.py`）禁止依赖 `fastapi`；
  - `system` schema ORM 模型与 `is_registration_enabled` / `get_system_prompt_overrides` 查询下沉在 `app/infra/system_models.py` 与 `app/infra/system_settings.py`。
- 凭据与密钥统一采用可逆加密：用户密码使用 `AES-256-GCM`（兼容历史 Argon2 并在登录时升级）；模型平台 API Key、SMTP 发信密码与个人 MinerU Token 统一复用 `app/core/crypto.py` 的 Fernet 加密原语。
- `modules/runs/engine` 适配 LangGraph。未启用知识库（`kb_ids` 为空）时，`workflows.py` 动态裁剪 `search_knowledge_base` 工具、跳过强制检索且不注入任何知识库提示词，彻底做到零 RAG 调用；仅在启用知识库且未召回相关内容时才告知用户未检索到资料。
- 主图执行单向无环链路 `START → route_node → [chitchat | normal] → END`（`orchestrator-4`）。回复分支直接逐 Token 实时流式推送给前端（`provisional=False`），同时由 `GraphStreamTranslator` + `StreamingComplianceMonitor` 执行**全链路双端并行合规审核**（同时审核用户输入与助手回复，严格执行控制台 `reviewer_rules` 与外部 `policies/` 规则）：
  - 请求发起即并行启动用户输入预审，流式输出期间达到 `40`（句末）~`80` 字及后续每增 `160` 字（单轮中途最多 5 次）持续送审，仅当全部过程审核均未判定违规时在流结束做一次收口核验；
  - 任一阶段判定违规即立刻取消主图流，通过 `checkpoint_writer.persist_compliance_violation` 移除违规原文并落盘告警卡片（极早输入拦截时自动补齐用户消息并将图推进至 `END`），下发 `compliance_violation` 事件隐藏原文。
- 模型目录按用户保存平台、模型（含数据库层大小写不敏感唯一索引 `ux_models_owner_platform_upstream_lower` 与免费额度状态）和默认职责。云端 API Key 严格按账号加密保存，无服务端兜底。
- PostgreSQL 包含 `identity`、`conversation`、`knowledge`、`model_catalog`、`system` 五个业务 Schema 以及 `checkpoint` 检查点 Schema。**全库统一遵循逻辑外键规范**（不建立物理 `FOREIGN KEY` 约束，关联一致性与级联清理由应用层事务显式维护，并由 `test_db_orm_alignment.py` 门禁守护）。
- 登录会话和轮换凭证摘要存于 PostgreSQL。Redis 提供会话撤销快照、两层解耦 RBAC 权限缓存、公告/系统配置与控制台列表读穿透缓存、滑动窗口限流、写接口幂等防重、SSE 断线续传缓冲及实时运行指标采集；所有 Redis 能力故障时静默降级回源 PostgreSQL。
- 环境使用 Conda。Windows 上用 `python -m app.main` 启动 API，用 `python -m app.worker` 启动独立入库消费者；Colab 音色训练脚本位于 `notebooks/train_piper_zh_onnx.ipynb`。空库首次启动由 Docker 执行 `01-schema.sql` 与 `02-checkpoint.sql` 建基线，后续改表通过 `deploy/postgres/migrations/` 与 `scripts/db_migrate.py up` 增量演进。详见 [数据库设计](database.md)。

## 前端

```text
frontend/src/
├── app/                     # 登录守卫、路由、AppLayout、SettingsLayout、Providers（含居中 Toast 与全局版本更新提示）与会话清理
├── assets/                  # 静态资源（登录页展示图等）
├── features/
│   ├── auth/                # 登录/注册（AuthPage 壳 + LoginForm / RegisterForm + useAvailabilityCheck / useEmailCodeCooldown）、会话状态与 RBAC 权限判定
│   ├── console/             # 管理员控制台（配置表驱动的 ConsolePage、analytics/* 数据大屏、用户/角色/接口（含前后端双端实时版本检查）/提示词/邮箱池/公告管理与顶部轮播公告）
│   ├── conversations/
│   │   ├── runtime/         # SSE 生命周期（含 Last-Event-ID 断线续传）、状态归约（支持实时流式与 compliance_violation 即时替换）、模型配置和挂载
│   │   ├── components/      # 会话视图、记忆化单轮历史（ConversationTurnItem + ConversationHistory）、滚动同步（useConversationScroll）、紧凑单行输入控件与账号菜单
│   │   ├── execution/       # 运行过程与工具展示
│   │   ├── hitl/            # 人工输入和决策卡片
│   │   └── voice/           # VAD 录音、转写、MP3/WAV 自适应播放、语速调节、自定义试听、自有 ONNX 音色导入导出（VoiceOnnxImportSection）与云端复刻
│   ├── diagnostics/         # 类内置浏览器多标签侧边工作面板（InspectorDrawer 外壳 + 固定 SseInspectorView + 可关闭 SourceTabView）
│   ├── knowledge/           # 知识库工作区（无模型建库/上传、DocumentIngestDialog 单文档独立向量模型选择、useQueuedKnowledgeConfig）与 MinerU 设置页
│   └── models/              # 模型控制台（平台/模型表 + ModelQuotaCells、默认职责、autoSelect + useAutoSelectDefaultRoles 领域内自动选型、百炼配额弹窗、增删改与强制删除表单）
├── protocol/                # HTTP、SSE、控制台（console.ts）与语音的强类型 DTO
├── shared/                  # 网络、SSE 解析、三大移动端浏览器软键盘视口同步（lib/visualViewport.ts）、全局版本轮询（lib/versionCheck.ts）、公共格式化工具（lib/format.ts）与统一 UI 基元（DataTable/ColumnFilter/Select(含 badge 徽章)/Dialog 等）
└── styles/                  # Tailwind v4 入口与全局排版/Markdown 样式
```

- `AppLayout` 装配导航、顶部轮播公告和对话/知识库工作区；`SettingsLayout` 独立承载「通用」设置路由（`/settings` 模型控制台、`/settings/knowledge` 知识库解析设置、`/settings/voice` 语音设置）；控制台（`/console`）按 RBAC 权限动态展示 7 大治理模块。
- 右侧工作面板（`InspectorDrawer`）在桌面端（`>= md`）与聊天区共用容器、支持拖拽调节宽度并持久化，顶部提供多标签栏（首位固定 `SseInspectorView` + 动态可关闭 `SourceTabView`）；移动端（`< md`）保持右侧滑出抽屉覆盖。
- 流式输出性能优化：`ChatView` 记忆化 `kbNameMap`，`ConversationHistory` 将单轮渲染下沉至带自定义浅比较的 `React.memo(ConversationTurnItem)`；`useConversationScroll` 通过 `ResizeObserver` 联动消息区同步上移，配合 `shared/lib/visualViewport.ts` 适配三大移动端浏览器；`shared/lib/versionCheck.ts` 定期检测线上新构建版本并推送一键刷新 Toast。
- 模型与语音自动选型：`autoSelect.ts` 在按模型领域区分并将专用/异步/视觉变体降权后，按「剩余额度最大 → 过期/刷新最快 → 名称自然排序」自动挑选最优候选并持久化。
- 全站数据列表统一复用共享 `DataTable` + `ColumnFilter`（基于 `@tanstack/react-table`）；全站下拉选择与弹窗统一复用 `@/shared/components/ui/Select`（支持轻量圆角 `badge` 徽章）与 `Dialog`。
- 前端分层依赖由 `frontend/eslint.config.js` 的 `no-restricted-imports` 门禁守护（禁止 `shared -> features|app`、`protocol -> features|app|shared` 以及跨 `feature` 直接导入内部 Zustand `store`）；修改前端时确保 `npx tsc -b` 与 `npx eslint src` 0 errors。
