# agent-react 架构与工程规范

项目是通用 Agent 工作台。核心链路包括自动编排、工具调用、持久化检查点、HITL、可回看的执行过程、语音对话，以及带来源的知识检索。后端与前端在同一仓库，接口以 [协议文档](protocol.md) 为准。

## 后端

```text
backend/app/
├── main.py                  # 应用工厂、路由挂载和启动入口
├── bootstrap.py             # 应用生命周期与依赖装配
├── worker.py                # 独立入库 Worker 进程入口与优雅停机
├── http.py                  # 请求日志、错误映射、CORS
├── core/                    # 配置、日志、错误、安全
├── common/                  # 可跨模块复用的类型
├── infra/                   # PostgreSQL、Checkpoint、Redis、Milvus、模型客户端、语音注册表与维护任务
└── modules/
    ├── auth/                # 账户、JWT、可撤销会话、刷新轮换与 RBAC 角色权限
    ├── console/             # 系统管理控制台（受 console:access 权限保护）
    ├── conversations/       # 会话元数据、归属、标题、删除
    ├── runs/                # 执行校验、尝试记录和 SSE API
    │   └── engine/          # LangGraph 图、工具、模型策略、事件和历史适配
    ├── voice/               # 语音转写、音色管理和最终回复播报
    ├── knowledge/           # 知识库、文档、用户级解析设置、归属和索引
    │   ├── ingestion/       # 分块建议、MinerU 解析、分块、队列消费
    │   └── retrieval/       # 查询扩展、召回、融合、重排
    └── models/              # 数据库模型目录、百炼动态同步/配额查询、职责绑定与管理 API
```

- HTTP 路由负责鉴权、输入验证和响应编码。业务服务协调仓储与能力。启动阶段装配统一执行图、会话执行权、知识库检索器与任务通知。
- `modules/runs/engine` 适配 LangGraph。图与工具通过运行上下文接收知识库检索能力，独立于 FastAPI 和知识库实现。公开 `RunEvent` 不携带 SDK 对象，由对话路由编码为 SSE。历史和待处理 HITL 由 `CheckpointHistory` 投影，短事务校验会话归属后再读 Checkpoint。
- 主图执行 `意图 → 闲聊 / 正常 → 审核`。启动时注入意图与标题判定、回复模型选择和审核判定策略。图节点负责状态更新与跳转，审核至多退回原分支修订一次。闲聊只调用回复模型，正常分支绑定共享工具集，遇到显式检索指令时先由工具节点执行一次检索。
- 模型目录按用户保存平台、模型和默认职责。同一用户在平台内复用连接配置，云端 API Key 严格按账号加密保存在 `model_catalog.platforms`（无服务端兜底）。客户端由工厂创建，PostgreSQL 通知只使对应用户的目录快照失效。DashScope 平台支持动态同步百炼兼容模型（过滤三方未开通市场模型、非兼容对话模型及仅异步嵌入模型，默认展示名与上游名称一致）以及查询实时限流与定价。新轮次保存当前四个对话职责的默认模型 ID、显式覆盖和挂载范围；HITL 恢复沿用该轮快照。
- 语音模块向模型目录解析 ASR、TTS 及百炼平台连接。模型注册表决定转写协议和合成策略。私有音色归账号所有，系统音色由合成模型标识，播报正文从已完成的会话检查点读取。
- PostgreSQL `identity`、`conversation`、`knowledge`、`model_catalog` 分别保存账号、会话运行、知识库业务数据与模型目录，`checkpoint` 保存图检查点。`conversation.run_attempts` 记录每次发送或恢复对应的 SSE `run_id`、图版本和终态。一个用户轮次跨多次恢复仍可对应多条尝试记录。现阶段执行权与 SSE 请求同生命周期，进程内由共享执行权防止同一会话并发和执行中删除。
- 上传保留原文件与待入库状态。富版式文档解析使用的 MinerU Token 按账号加密保存在 `knowledge.user_settings`，服务端不提供公共兜底；确认入库或重试富格式文档时校验当前账号已配置个人 Token。确认入库时，文档状态、分块参数、模型及目标索引代际与任务通知在同一 PostgreSQL 事务提交。独立 Worker 使用 `SKIP LOCKED` 并行领取，续租记录所有权，文档锁保护同一文档的解析与外部向量写入。已解析批次和原文件需保存在共享存储。
- 入库流程固定为领取、恢复产物、解析、切分、写向量、校验并发布。Worker 入口装配解析、标题整理、分块和向量索引适配器。流程负责租约、代际校验、重排、异常清理和最终发布。解析原文先写入检查点，标题整理失败会记录原因并用原文继续分块。
- 模型代际按 Milvus 集合隔离。Worker 最终发布时在短事务中再次核对模型代际和租约，代际变更时清理本次旧代际写入并复用解析产物重排。管理员或所有者的批量重建覆盖已就绪文档。
- 登录会话和轮换凭证摘要存于 PostgreSQL。Redis 缓存会话状态并维护登录、对话执行限流。会话撤销通过 PostgreSQL 事务通知 API，已建立的对话和知识库 SSE 随会话撤销关闭。
- 召回测试和 Agent 工具共用检索器。多查询、父块过滤及 RRF 融合、可选重排依次执行。每个向量模型使用独立 Milvus 集合。历史引用保存检索时的来源快照。
- 环境使用 Conda。Windows 上用 `python -m app.main` 启动 API，用 `python -m app.worker` 启动独立入库消费者。两个入口都使用 SelectorEventLoop。Docker 首次初始化 PostgreSQL 数据卷时执行 `01-schema.sql` 与 `02-checkpoint.sql`，一次性建好全部业务表、索引、触发器与检查点表，后端启动时只做只读自检。字段和关联见 [数据库设计](database.md)。

## 前端

```text
frontend/src/
├── app/                     # 登录守卫、路由、AppLayout、SettingsLayout 与会话清理
├── assets/                  # 静态资源（登录页展示图等）
├── features/
│   ├── auth/                # 登录/注册、会话状态与 RBAC 权限判定
│   ├── console/             # 管理员控制台页面（/console）
│   ├── conversations/
│   │   ├── runtime/         # SSE 生命周期、状态归约、模型配置和挂载
│   │   ├── components/      # 会话视图、历史、引用、输入控件、账号菜单与职责选型
│   │   ├── execution/       # 运行过程与工具展示
│   │   ├── hitl/            # 人工输入和决策卡片
│   │   └── voice/           # VAD 录音、转写、播报控制与语音设置页
│   ├── diagnostics/         # 检查器与事件观察接口
│   ├── knowledge/           # 知识库工作区、文档入库、召回测试与 MinerU 解析设置页
│   └── models/              # 模型控制台（平台/模型表、默认职责、百炼配额弹窗、增删改表单）
├── protocol/                # HTTP、SSE 与语音的 DTO
├── shared/                  # 网络、SSE 解析与统一 UI 基元（Button/Dialog/Input/Select/Switch）
└── styles/                  # Tailwind v4 入口与全局排版/Markdown 样式
```

- `AppLayout` 装配导航和对话/知识库工作区；`SettingsLayout` 独立承载「通用」设置路由（`/settings` 模型控制台、`/settings/knowledge` 知识库解析设置、`/settings/voice` 语音设置）。`ConversationWorkspace` 管理会话历史同步、模型覆盖、挂载和流式命令。`ConversationHistory` 渲染正文、可回看的过程及引用。
- TanStack Query 保存服务端数据，Zustand 保存实时状态和本地选择，`conversations/runtime/reducer.ts` 负责纯事件归约。请求控制器负责隔离旧连接、切换会话及退出后的回调。
- 聊天输入框的模型选择器（独立左右分栏滚动 + 搜索）与模型控制台共用 PostgreSQL `model_catalog.role_bindings` 表，修改即时双向同步并跨会话、跨设备生效；HITL 恢复沿用检查点。
- 模型与平台目录表格基于 `@tanstack/react-table` 与 `@radix-ui/react-popover` 构建，表头与底部分页固定、数据区独立滚动、单元格与操作居中；全站下拉选择统一复用 `@/shared/components/ui/Select`。
- 对话事件更新运行状态，并通过诊断接口供检查器观察。服务端快照按需查询。知识库通过 SSE 通知失效缓存，重连后查询最新列表。
- 修改前端时执行 `npm run lint` 和 `npm run build`。端到端优先验收发送、标题更新、暂停、刷新恢复、引用和文件入库。

