# agent-react 架构与工程规范

项目是通用 Agent 工作台。核心链路包括自动编排、工具调用、持久化检查点、HITL、可回看的执行过程、语音对话、带来源的知识检索，以及 RBAC 系统管理控制台与数据大屏。后端与前端在同一仓库，接口以 [协议文档](protocol.md) 为准，发布验收接口见 [对外发布契约](deploy-contract.md)。

## 后端

```text
backend/app/
├── main.py                  # 应用工厂、路由挂载和启动入口
├── bootstrap.py             # 应用生命周期与依赖装配（含后台维护与指标刷盘）
├── worker.py                # 独立入库 Worker 进程入口与优雅停机
├── http.py                  # 请求日志、错误映射、CORS
├── core/                    # 配置、日志、错误、安全与共享加解密原语（crypto.py）
├── common/                  # 可跨模块复用的类型
├── infra/                   # PostgreSQL、system_models/system_settings、Checkpoint、Redis（含 cache_get_or_load_list）、限流/幂等、指标采集、发信邮箱池、Milvus、模型与语音客户端
└── modules/
    ├── auth/                # 账户、实时查重、邮箱验证码注册、JWT、可撤销会话、刷新轮换与 RBAC 权限
    ├── console/             # 系统管理控制台（service.py 门面 + 5 子域服务 + users/roles/content 拆分页仓储 + analytics.py）
    ├── conversations/       # 会话元数据、归属、标题、删除
    ├── runs/                # 执行校验、尝试记录、Redis Streams 断线续传缓冲和 SSE API
    │   └── engine/          # LangGraph 图、工具、模型策略、合规规则加载、事件和历史适配
    ├── voice/               # 语音转写、音色管理和最终回复播报
    ├── knowledge/           # 知识库（含重命名/编辑）、文档、用户级解析设置、归属和索引
    │   ├── ingestion/       # 分块建议、MinerU 解析、分块、队列消费
    │   └── retrieval/       # 查询扩展、召回、融合、重排
    └── models/              # 数据库模型目录、catalog_sync 运行时同步器、百炼动态同步/配额查询与管理 API
```

- HTTP 路由负责鉴权、输入验证和响应编码。业务服务协调仓储与能力；复杂模块按单一职责（SRP）拆分子域并以 Facade 对外暴露稳定入口（如 `console/service.py` 组合 5 个子域服务，`console/repository.py` 聚合 `users_repository.py` / `roles_repository.py` / `content_repository.py`，`models/catalog_sync.py` 独立负责运行时 `ModelRegistry` 快照构建与 `LISTEN/NOTIFY` 失效同步）。
- 依赖方向严格单向：`modules -> (core, common, infra)`，不存在 `infra -> modules` 或 `auth -> console` 反向依赖；`system` schema ORM 模型与 `is_registration_enabled` 查询下沉在 `app/infra/system_models.py` 与 `app/infra/system_settings.py`。
- 凭据与密钥统一采用可逆加密：用户密码使用 `AES-256-GCM`（兼容历史 Argon2 并在登录时升级）；模型平台 API Key、SMTP 发信密码与个人 MinerU Token 统一复用 `app/core/crypto.py` 的 Fernet 加密原语。
- `modules/runs/engine` 适配 LangGraph。图与工具通过运行上下文接收知识库检索能力，独立于 FastAPI 和知识库实现。公开 `RunEvent` 不携带 SDK 对象，由对话路由编码为 SSE，同时写入 Redis Streams 缓冲支持 `Last-Event-ID` 断线续传。历史和待处理 HITL 由 `CheckpointHistory` 投影，短事务校验会话归属后再读 Checkpoint。
- 主图执行单向无环链路 `START → route_node → [chitchat | normal] → review_node → END`。启动时注入意图与标题判定、回复模型选择和合规审核策略。`review_node` 负责基于规则说明与使用条款（支持 `prompts/reviewer.py` 内联规则及 `prompts/policies/` 或 `REVIEW_POLICY_DIR` 外部 `.md`/`.txt` 热加载规则文件）做单次合规检查：未违规直接放行，违规时撤回原草稿并替换为合规拦截说明后直接结束，不再打回重答。闲聊只调用回复模型，正常分支绑定共享工具集，遇到显式检索指令时先由工具节点执行一次检索。
- 模型目录按用户保存平台、模型和默认职责。同一用户在平台内复用连接配置，云端 API Key 严格按账号加密保存在 `model_catalog.platforms`（无服务端兜底）。客户端由工厂创建，PostgreSQL 通知只使对应用户的目录快照失效。DashScope 平台支持动态同步百炼兼容模型以及查询实时限流与定价（Redis 短时缓存）。
- 语音模块向模型目录解析 ASR、TTS 及百炼平台连接。模型注册表决定转写协议和合成策略。私有音色归账号所有，系统音色由合成模型标识，播报正文从已完成的会话检查点读取。
- PostgreSQL 包含 `identity`、`conversation`、`knowledge`、`model_catalog`、`system` 五个业务 Schema 以及 `checkpoint` 检查点 Schema。**全库统一遵循逻辑外键规范**（不建立物理 `FOREIGN KEY` 约束，关联一致性与级联清理由应用层事务显式维护，并由 `test_db_orm_alignment.py` 门禁守护）。
- 上传保留原文件与待入库状态。富版式文档解析使用的 MinerU Token 按账号加密保存在 `knowledge.user_settings`，服务端不提供公共兜底；确认入库时，文档状态、分块参数、模型及目标索引代际与任务通知在同一 PostgreSQL 事务提交。独立 Worker 使用 `SKIP LOCKED` 并行领取，续租记录所有权，文档锁保护同一文档的解析与外部向量写入。
- 登录会话和轮换凭证摘要存于 PostgreSQL。Redis 提供会话撤销快照、两层解耦 RBAC 权限缓存、公告/系统配置与控制台列表读穿透缓存（`cache_get_or_load_list`）、滑动窗口限流、写接口幂等防重、SSE 断线续传缓冲及实时运行指标采集（定时刷盘至 `system.daily_metrics`）；所有 Redis 能力在故障时均可静默降级回源 PostgreSQL。
- 召回测试和 Agent 工具共用检索器。多查询、父块过滤及 RRF 融合、可选重排依次执行。每个向量模型使用独立 Milvus 集合。历史引用保存检索时的来源快照。
- 环境使用 Conda。Windows 上用 `python -m app.main` 启动 API，用 `python -m app.worker` 启动独立入库消费者（均使用 SelectorEventLoop）。空库首次启动由 Docker 执行 `01-schema.sql` 与 `02-checkpoint.sql` 建基线，后续改表通过 `deploy/postgres/migrations/` 与 `scripts/db_migrate.py up` 增量演进。详见 [数据库设计](database.md)。

## 前端

```text
frontend/src/
├── app/                     # 登录守卫、路由、AppLayout、SettingsLayout、Providers（含居中 Toast）与会话清理
├── assets/                  # 静态资源（登录页展示图等）
├── features/
│   ├── auth/                # 登录/注册（含独立 AuthShowcasePanel、实时查重、行内错误提示）、会话状态与 RBAC 权限判定
│   ├── console/             # 管理员控制台（拆分后的 analytics/* 数据大屏、用户/角色/接口/邮箱池/公告管理与顶部轮播公告）
│   ├── conversations/
│   │   ├── runtime/         # SSE 生命周期（含 Last-Event-ID 断线续传）、状态归约、模型配置和挂载
│   │   ├── components/      # 会话视图、历史、引用、输入控件、账号菜单与职责选型
│   │   ├── execution/       # 运行过程与工具展示
│   │   ├── hitl/            # 人工输入和决策卡片
│   │   └── voice/           # VAD 录音、转写、播报控制与语音设置页
│   ├── diagnostics/         # 检查器与事件观察接口
│   ├── knowledge/           # 知识库工作区（拆分后的文档/新建/编辑/召回测试面板）与 MinerU 设置页
│   └── models/              # 模型控制台（平台/模型表、默认职责、百炼配额弹窗、增删改表单）
├── protocol/                # HTTP、SSE、控制台（console.ts）与语音的强类型 DTO
├── shared/                  # 网络、SSE 解析、公共格式化工具（lib/format.ts）与统一 UI 基元（DataTable/ColumnFilter/Select/Dialog 等）
└── styles/                  # Tailwind v4 入口与全局排版/Markdown 样式
```

- `AppLayout` 装配导航、顶部轮播公告（`AnnouncementBanner`，支持点击查看完整详情弹窗）和对话/知识库工作区；`SettingsLayout` 独立承载「通用」设置路由（`/settings` 模型控制台、`/settings/knowledge` 知识库解析设置、`/settings/voice` 语音设置）；控制台（`/console`）按 RBAC 权限动态展示 6 大治理模块。
- 系统数据大屏（`AnalyticsDashboard.tsx` + `analytics/*` 子组件）采用顶部「数据概览 / 运行明细」Tab 切换，基于 **Recharts** 呈现带环比与 Sparkline 的 KPI、组合趋势图、状态环形图、RAG 入库流水线、模型资产分布与活跃用户 Top 5 榜单；运行明细复用系统统一 `DataTable`。
- TanStack Query 保存服务端数据，Zustand 保存实时状态和本地选择，`conversations/runtime/reducer.ts` 负责纯事件归约。
- 全站数据列表统一复用共享 `DataTable` + `ColumnFilter`（基于 `@tanstack/react-table`），具备默认最大视口高度、粘性表头、独立滚动与常驻分页栏（默认 10 条/页），支持按需关闭搜索框，启用搜索时统一收敛为单一主字段搜索；全站下拉选择与弹窗统一复用 `@/shared/components/ui/Select` 与 `Dialog`。
- 修改前端时确保 `npx tsc -b` 与 `npx eslint src` 0 errors。
