# agent-react 架构与工程规范

项目是通用 Agent 工作台。核心链路包括自动编排、工具调用、持久化检查点、HITL、可回看的执行过程，以及带来源的知识检索。后端与前端在同一仓库，接口以 [协议文档](protocol.md) 为准。更长周期的演进见 [重设计方案](redesign.md)。

## 后端

```text
backend/app/
├── main.py                  # 应用工厂、路由挂载和启动入口
├── bootstrap.py             # 应用生命周期与依赖装配
├── http.py                  # 请求日志、错误映射、CORS
├── core/                    # 配置、日志、错误、安全
├── common/                  # 可跨模块复用的类型
├── infra/                   # PostgreSQL、Checkpoint、模型客户端、Milvus
└── modules/
    ├── auth/                # 账户与 JWT
    ├── conversations/       # 会话元数据、归属、标题、删除
    ├── runs/                # 执行校验、尝试记录和 SSE API
    │   └── engine/          # LangGraph 图、工具、模型策略、事件和历史适配
    ├── knowledge/           # 知识库、文档、配置、归属和索引
    │   ├── ingestion/       # 分块建议、解析、分块、队列消费
    │   └── retrieval/       # 查询扩展、召回、融合、重排
    └── models/              # 模型目录与兼容的 Agent 元数据 API
```

- HTTP 路由负责鉴权、输入验证和响应编码。业务服务协调仓储与能力。启动阶段装配应用内共享的 Agent 注册表、会话执行权、知识库检索器与任务通知。
- `modules/runs/engine` 适配 LangGraph。图与工具通过运行上下文接收知识库检索能力，独立于 FastAPI 和知识库实现。公开 `RunEvent` 不携带 SDK 对象，由对话路由编码为 SSE。历史和待处理 HITL 由 `CheckpointHistory` 投影，短事务校验会话归属后再读 Checkpoint。
- 主图保留 `route_node → task_agent | knowledge_agent | chitchat | fallback → review_node`。图节点名、会话 Checkpoint 键和恢复载荷保持兼容。恢复使用原轮次挂载的知识库与模型覆盖值。模型客户端由现有工厂创建并由注册表复用，模型和工具调用中间件作用于指定的工作流步骤。
- PostgreSQL `biz` 保存用户、会话、执行尝试、知识库和文档，`agent` 保存图检查点。`chat_run_attempts` 记录每次发送或恢复对应的 SSE `run_id`、图版本和终态。一个用户轮次跨多次恢复仍可对应多条尝试记录。现阶段执行权与 SSE 请求同生命周期，进程内由共享执行权防止同一会话并发和执行中删除。
- 上传保留原文件与待入库状态。分块建议使用文件元数据与本地结构统计。确认时保存分块及向量模型快照，再提交后台队列。Worker 使用 PostgreSQL advisory lock 串行消费队列，已解析批次和原文件需保存在共享存储。
- 召回测试和 Agent 工具共用检索器。多查询、父块过滤及 RRF 融合、可选重排依次执行。每个向量模型使用独立 Milvus 集合。历史引用保存检索时的来源快照。
- 环境使用 Conda。Windows 上用 `python -m app.main` 启动，入口显式使用 SelectorEventLoop。Docker 初始化和已有数据卷启动迁移共同维护 `biz` 表结构。

## 前端

```text
frontend/src/
├── app/                     # 登录、路由、导航与会话清理
├── features/
│   ├── auth/
│   ├── conversations/
│   │   ├── runtime/         # SSE 生命周期、状态归约、模型配置和挂载
│   │   ├── components/      # 会话视图、历史、引用与输入控件
│   │   ├── execution/       # 运行过程与工具展示
│   │   └── hitl/            # 人工输入和决策卡片
│   ├── diagnostics/         # 检查器与事件观察接口
│   ├── knowledge/           # 文件、策略、入库和召回测试
│   └── models/              # 模型目录查询
├── protocol/                # HTTP 与 SSE 的 DTO
└── shared/                  # 网络和通用 UI 基元
```

- `AppLayout` 装配导航和工作区。`ConversationWorkspace` 管理会话历史同步、模型覆盖、挂载和流式命令。`ConversationHistory` 渲染正文、可回看的过程及引用。
- TanStack Query 保存服务端数据，Zustand 保存实时状态和本地选择，`conversations/runtime/reducer.ts` 负责纯事件归约。请求控制器负责隔离旧连接、切换会话及退出后的回调。
- 对话事件更新运行状态，并通过诊断接口供检查器观察。服务端快照按需查询。知识库通过 SSE 通知失效缓存，重连后查询最新列表。
- 修改前端时执行 `npm run lint` 和 `npm run build`。端到端优先验收发送、标题更新、暂停、刷新恢复、引用和文件入库。

## 迁移边界

当前代码已切换到新模块边界并保留现有 HTTP 契约。独立执行队列、可重放事件日志、业务历史回填和索引版本切换属于后续数据迁移阶段。
