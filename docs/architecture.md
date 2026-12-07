# agent-react 架构与工程规范

项目是通用 Agent 工作台。核心链路包括自动编排、实时逐 Token 流式输出与并行旁路合规拦截、工具调用、持久化检查点、HITL、可回看的执行过程、语音对话、带来源的知识检索，以及 RBAC 系统管理控制台与数据大屏。后端与前端在同一仓库，接口以 [协议文档](protocol.md) 为准，发布验收接口见 [对外发布契约](deploy-contract.md)。

## 后端

```text
backend/app/
├── main.py                  # 应用工厂、路由挂载和启动入口
├── bootstrap.py             # 应用生命周期与依赖装配（含后台维护与指标刷盘）
├── worker.py                # 独立入库 Worker 进程入口与优雅停机
├── http.py                  # 请求日志、错误映射、CORS
├── core/                    # 配置、日志、错误、安全与共享加解密原语（crypto.py）
├── common/                  # 可跨模块复用的类型与默认系统提示词元数据（prompts.py）
├── infra/                   # PostgreSQL、system_models/system_settings、Checkpoint、Redis、限流/幂等、指标采集、发信邮箱池、Milvus、LLM（strategies + factory + registry）、model_quota 与语音（speech/audio_codec + ws_protocol + dashscope）
└── modules/
    ├── auth/                # 账户、实时查重、邮箱验证码注册、JWT、可撤销会话、刷新轮换与 RBAC 权限
    ├── console/             # 系统管理控制台（service.py 门面 + 6 子域服务 + users/roles/content 拆分页仓储 + analytics / analytics_metrics / analytics_schemas）
    ├── conversations/       # 会话元数据、归属、标题、删除
    ├── runs/                # 执行校验、尝试记录、Redis Streams 断线续传缓冲和 SSE API
    │   └── engine/          # LangGraph 主图、工具、模型策略、StreamingComplianceMonitor、checkpoint_writer、事件翻译与历史适配
    ├── voice/               # 语音转写、音色管理和最终回复播报
    ├── knowledge/           # 知识库门面（service.py）+ document_service.py + vector_cleanup.py
    │   ├── ingestion/       # 分块建议、MinerU 解析、parse 后 LLM 修复优化（repairer.py / document_repair）、分块、队列消费
    │   └── retrieval/       # 查询扩展、召回、融合、重排（HybridParentRetriever 拆解策略解析、范围分组与窗口召回）
    └── models/              # 模型目录门面（service.py）+ bailian_service.py + bailian_catalog.py + speech_service.py + catalog_sync 运行时同步器
```

- HTTP 路由负责鉴权、输入验证和响应编码。业务服务协调仓储与能力；复杂模块按单一职责（SRP）拆分子域并以 Facade 对外暴露稳定入口：
  - `console/service.py` 组合 6 个子域服务（用户、角色、受控接口、系统提示词、公告、发信邮箱池），`console/analytics.py` 拆出 `analytics_metrics.py` 与 `analytics_schemas.py`；
  - `models/service.py` 组合 `bailian_service.py`（132 个百炼免费额度模型全量去重导入、限流定价同步与有效期计算）与 `speech_service.py`（含额度透出），`models/catalog_sync.py` 独立负责运行时 `ModelRegistry` 快照构建与 `LISTEN/NOTIFY` 失效同步；删除模型与平台采用两步确认，首次返回受影响引用清单，`force=true` 时在同一事务内解除默认职责绑定、清理知识库重排引用、终止进行中的关联入库任务与本地音色记录后再删除；
  - `infra/llm/strategies.py` 采用 Strategy + Registry + Template Method 模式对接四大平台官方包（`langchain-ollama` / `langchain-openai` / `langchain-deepseek` / `langchain-qwq`），`ModelFactory` 统一委派至平台策略对象；`infra/model_quota.py` 负责调用额度消耗累加及百炼 403 `AllocationQuota.FreeTierOnly` 即时熔断标记；
  - `knowledge/service.py` 组合 `document_service.py` 与 `vector_cleanup.py`；`knowledge/ingestion/repairer.py` 在 MinerU 与各解析器之后执行代码块感知分段与防幻觉 LLM 文档修复优化（独立绑定 `document_repair` 职责与提示词）；`knowledge/retrieval/retriever.py` 将检索策略解析、模型范围分组与窗口扩召解耦为独立内部阶段；
  - `infra/speech/dashscope.py` 组合 `audio_codec.py`（纯 WAV/PCM 编解码）与 `ws_protocol.py`（WebSocket 帧协议与 TTS 策略）。
- **依赖方向严格单向且由静态 AST 测试强制门禁**（`backend/tests/test_internal_imports.py` 的 `test_layer_dependency_boundaries`）：
  - `modules -> (core, common, infra)`，禁止 `core`/`common`/`infra` 反向依赖 `modules`，禁止 `auth` 反向依赖 `console`；
  - `modules/runs/engine/` 禁止依赖 `fastapi` 或其他业务模块，所有业务仓储（`modules/**/*repository*.py`）禁止依赖 `fastapi`；
  - `system` schema ORM 模型与 `is_registration_enabled` / `get_system_prompt_overrides` 查询下沉在 `app/infra/system_models.py` 与 `app/infra/system_settings.py`。
- 凭据与密钥统一采用可逆加密：用户密码使用 `AES-256-GCM`（兼容历史 Argon2 并在登录时升级）；模型平台 API Key、SMTP 发信密码与个人 MinerU Token 统一复用 `app/core/crypto.py` 的 Fernet 加密原语。
- `modules/runs/engine` 适配 LangGraph。图与工具通过运行上下文接收知识库检索能力与系统提示词覆盖，独立于 FastAPI 和知识库实现。公开 `RunEvent` 不携带 SDK 对象，由 `GraphStreamTranslator`（含 `classify_execution_error` 上游异常分类映射）输出并由对话路由编码为 SSE，同时写入 Redis Streams 缓冲支持 `Last-Event-ID` 断线续传。历史和待处理 HITL 由 `CheckpointHistory` 投影，短事务校验会话归属后再读 Checkpoint。
- 主图执行单向无环链路 `START → route_node → [chitchat | normal] → END`（`orchestrator-4`）。回复分支直接逐 Token 实时流式推送给前端（`provisional=False`），同时由 `GraphStreamTranslator` + `StreamingComplianceMonitor` 旁路复制副本并行调用合规审核策略（支持控制台 `system_prompts` 中的 `reviewer` / `reviewer_rules` 以及外部 `prompts/policies/` 或 `REVIEW_POLICY_DIR` `.md`/`.txt` 热加载规则）：
  - 达到语义窗口阈值（首段 `240~400` 字、后续每增 `600` 字，单轮中途最多 3 次）及流结束收口时核验；
  - 一旦判定违规，立即取消主图流并通过 `checkpoint_writer.persist_compliance_violation`（流中途取消时附带 `as_node` 推进挂起回复节点至 `END`）移除违规原文、落盘合规告警卡片占位，同时向前端下发 `compliance_violation` 信号隐藏已流出内容并展示规则告警卡片。
- 模型目录按用户保存平台、模型（含数据库层大小写不敏感唯一索引 `ux_models_owner_platform_upstream_lower` 与免费额度状态）和默认职责。同一用户在平台内复用连接配置，云端 API Key 严格按账号加密保存在 `model_catalog.platforms`（无服务端兜底）。客户端由工厂策略创建，PostgreSQL 通知只使对应用户的目录快照失效。DashScope 平台支持全量免费额度模型导入以及查询实时限流与定价（Redis 短时缓存）。
- 语音模块向模型目录解析 ASR、TTS 及百炼平台连接（透出额度与到期策略）。模型注册表决定转写协议和合成策略。私有音色归账号所有，系统音色由合成模型标识，播报正文从已完成的会话检查点读取。
- PostgreSQL 包含 `identity`、`conversation`、`knowledge`、`model_catalog`、`system` 五个业务 Schema 以及 `checkpoint` 检查点 Schema。**全库统一遵循逻辑外键规范**（不建立物理 `FOREIGN KEY` 约束，关联一致性与级联清理由应用层事务显式维护，并由 `test_db_orm_alignment.py` 门禁守护）。
- 上传保留原文件与待入库状态。富版式文档解析使用的 MinerU Token 按账号加密保存在 `knowledge.user_settings`，服务端不提供公共兜底；确认入库时，文档状态、分块参数、模型及目标索引代际与任务通知在同一 PostgreSQL 事务提交。独立 Worker 使用 `SKIP LOCKED` 并行领取，续租记录所有权，文档锁保护同一文档的解析与外部向量写入。
- 登录会话和轮换凭证摘要存于 PostgreSQL。Redis 提供会话撤销快照、两层解耦 RBAC 权限缓存、公告/系统配置与控制台列表读穿透缓存（`cache_get_or_load_list`）、滑动窗口限流、写接口幂等防重、SSE 断线续传缓冲及实时运行指标采集（定时刷盘至 `system.daily_metrics`）；所有 Redis 能力在故障时均可静默降级回源 PostgreSQL。
- 召回测试和 Agent 工具共用检索器。多查询、父块过滤及 RRF 融合、可选重排依次执行。每个向量模型使用独立 Milvus 集合。历史引用保存检索时的来源快照。
- 环境使用 Conda。Windows 上用 `python -m app.main` 启动 API，用 `python -m app.worker` 启动独立入库消费者（均使用 SelectorEventLoop）。空库首次启动由 Docker 执行 `01-schema.sql` 与 `02-checkpoint.sql` 建基线，后续改表通过 `deploy/postgres/migrations/` 与 `scripts/db_migrate.py up` 增量演进。详见 [数据库设计](database.md)。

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
│   │   └── voice/           # VAD 录音、转写、播报控制与语音设置页（含 VoiceEnrollmentSection 与智能默认选型）
│   ├── diagnostics/         # 类内置浏览器多标签侧边工作面板（InspectorDrawer 外壳 + 固定 SseInspectorView + 可关闭 SourceTabView）
│   ├── knowledge/           # 知识库工作区（含 useQueuedKnowledgeConfig 串行配置补丁 Hook、文档/新建/编辑/召回测试面板）与 MinerU 设置页
│   └── models/              # 模型控制台（平台/模型表 + ModelQuotaCells、默认职责、autoSelect + useAutoSelectDefaultRoles 领域内自动选型、百炼配额弹窗、增删改与强制删除表单）
├── protocol/                # HTTP、SSE、控制台（console.ts）与语音的强类型 DTO
├── shared/                  # 网络、SSE 解析、三大移动端浏览器软键盘视口同步（lib/visualViewport.ts）、全局版本轮询（lib/versionCheck.ts）、公共格式化工具（lib/format.ts）与统一 UI 基元（DataTable/ColumnFilter/Select/Dialog 等）
└── styles/                  # Tailwind v4 入口与全局排版/Markdown 样式
```

- `AppLayout` 装配导航、顶部轮播公告（`AnnouncementBanner`，支持点击查看完整详情弹窗）和对话/知识库工作区；会话删除采用乐观更新并即时切离；`SettingsLayout` 独立承载「通用」设置路由（`/settings` 模型控制台、`/settings/knowledge` 知识库解析设置、`/settings/voice` 语音设置）；控制台（`/console`）按 RBAC 权限动态展示 7 大治理模块（数据大屏、用户、角色、接口、提示词、邮箱、公告）。
- 右侧工作面板（`InspectorDrawer`）在桌面端（`>= md`）与聊天区共用容器、支持拖拽调节宽度并持久化至 `localStorage`，顶部提供类内置浏览器多标签栏（首位固定不可关闭的 `SseInspectorView` + 动态可关闭的 `SourceTabView`，所有引用溯源统一在侧边栏标签页查看）；移动端（`< md`）保持右侧滑出抽屉覆盖。
- 流式输出性能优化：`ChatView` 记忆化 `kbNameMap`，`ConversationHistory` 将单轮渲染下沉至带自定义浅比较的 `React.memo(ConversationTurnItem)`，流式高频推送期间历史已完成轮次零重复渲染与 Markdown 重解析；`useConversationScroll` 通过 `ResizeObserver` 联动消息区同步上移，配合 `shared/lib/visualViewport.ts` 统一适配 Chrome / Safari / Firefox 三大移动端浏览器；`shared/lib/versionCheck.ts` 定期与切回标签页时检测线上新构建版本并推送一键刷新 Toast。
- 模型与语音自动选型：`autoSelect.ts` 在按模型领域区分（对话 / 向量 / 重排 / 语音）并将专用/异步/视觉变体降权后，按「剩余额度最大 → 过期/刷新最快 → 名称自然排序」为未配置默认职责与语音模型自动挑选最优候选并持久化。
- 系统数据大屏（`AnalyticsDashboard.tsx` + `analytics/*` 子组件）采用顶部「数据概览 / 运行明细」Tab 切换，基于 **Recharts** 呈现带环比与 Sparkline 的 KPI、组合趋势图、状态环形图、RAG 入库流水线、模型资产分布与活跃用户 Top 5 榜单；运行明细复用系统统一 `DataTable`。
- TanStack Query 保存服务端数据，Zustand 保存实时状态和本地选择，`conversations/runtime/reducer.ts` 负责纯事件归约。
- 全站数据列表统一复用共享 `DataTable` + `ColumnFilter`（基于 `@tanstack/react-table`），具备默认最大视口高度、粘性表头、独立滚动与常驻分页栏（默认 10 条/页），支持按需关闭搜索框，启用搜索时统一收敛为单一主字段搜索；全站下拉选择与弹窗统一复用 `@/shared/components/ui/Select` 与 `Dialog`。
- 前端分层依赖由 `frontend/eslint.config.js` 的 `no-restricted-imports` 门禁守护（禁止 `shared -> features|app`、`protocol -> features|app|shared` 以及跨 `feature` 直接导入内部 Zustand `store`）；修改前端时确保 `npx tsc -b` 与 `npx eslint src` 0 errors。
