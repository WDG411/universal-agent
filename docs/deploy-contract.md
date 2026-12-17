# 对外发布契约（Deploy Contract）

本文档定义 `agent-react` 业务仓库与外部自动化部署系统之间**最小化、脱敏的公开接口契约**。  
本仓库仅维护应用代码、自动化门禁与下述契约接口；服务器拓扑、内网中继、重试队列、告警通道、Caddy / systemd 模板及灾备手册均由独立的私有运维仓库维护，不写入本公开仓库。

---

## 1. 主干提交与 `[deploy: ...]` 指令标签

所有发布均通过原生 `git` 命令合并或推送至 `main` 分支（如需合并 PR 请使用 **`merge`** 方式，避免 `squash` / `rebase` 改写提交标题），并在最终合入 `main` 的提交标题中附带 `[deploy: <actions>]` 标签。

- **匹配正则**：`\[deploy:\s*([a-z0-9_,\s-]+)\]`（每次 `main` 合并提交仅允许出现 1 个标签）。
- **允许动作白名单**：

| 动作 | 语义 | 组合规则 |
| :--- | :--- | :--- |
| `skip` | 仅同步 Git 对象并记录已处理的 SHA；不构建、不迁移、不重启业务服务 | **仅可单独使用** |
| `auto` | 默认动作；由部署端对比「上次成功部署 SHA → 目标 SHA」的文件变更自动推导动作 | **仅可单独使用** |
| `migrate` | 备份数据库后执行编号增量迁移（`deploy/migrations/001_schema.sql` 等） | 可多选组合 |
| `frontend` | 使用 Node.js 22.13+（22.x）构建前端静态产物并原子切换 | 可多选组合 |
| `backend` | 构建全 Rust Cargo Workspace（`gateway-server`、`voice-media` 与 `pstn-bridge`）并原子切换重启控制面服务；语音媒体进程 `voice-media` 与 GPU `cosyvoice-tts.service :19880` 独立常驻，业务发版不中断在线通话 | 可多选组合 |
| `all` | 等价于 `migrate, frontend, backend`（不包含 `seed`） | 可与 `seed` 组合 |
| `seed` | 显式执行私有系统基线种子；`auto` 与 `all` 均不包含它 | 显式指定 |

---

## 2. 版本注入与健康探针契约

为区分代码版本与产物哈希（例如仅改动后端或文档时前端 JS 文件名不变），前后端各自独立注入目标提交 SHA，并在切流时原子生效。

### 2.1 后端运行时注入与探针
- **运行架构**：全 Rust Cargo Workspace（`gateway-server` 控制面二进制 + `voice-media` 独立 LiveKit WebRTC 媒体二进制 + `pstn-bridge` 独立 PSTN 电话桥接二进制 + `ai-runtime` 共享核心库），配合独立 GPU `cosyvoice-tts.service :19880` 与 LiveKit SFU。
- **注入方式**：部署端在启动 `gateway-server` 二进制进程时通过运行环境注入：
  - `APP_GIT_SHA`：目标提交完整或短 SHA；
  - `APP_DEPLOYED_AT`：本次部署时间戳（ISO 8601，可选）。
- **使用约束（严禁定时轮询）**：`/health` 与 `/health/ready` 仅用于发布切流验收与人工按需排障，**严禁配置任何后台定时轮询健康检查**（包括容器 `healthcheck` 与外部 `systemd timer` / cron 周期探活）。
- **存活探针**：`GET /health`（免鉴权，轻量无外部 I/O）固定返回：
  ```json
  {
    "status": "ok",
    "git_sha": "<APP_GIT_SHA 或 null>",
    "deployed_at": "<APP_DEPLOYED_AT 或 null>"
  }
  ```
- **全量依赖就绪探针**：`GET /health/ready`（免鉴权，实测 PostgreSQL、Redis、MinIO、Milvus 及可选 RabbitMQ，单项 3 秒超时；当后台关闭 `knowledge_entry` 开关时自动跳过 Milvus 强校验并返回 `disabled`）：
  - 全部通过返回 HTTP `200`；任一不可用返回 HTTP `503` 及具体故障项：
  ```json
  {
    "status": "ok | degraded",
    "git_sha": "<APP_GIT_SHA 或 null>",
    "deployed_at": "<APP_DEPLOYED_AT 或 null>",
    "checks": {
      "postgres": "ok",
      "redis": "ok",
      "minio": "ok",
      "milvus": "ok"
    }
  }
  ```

### 2.2 前端构建期注入
- **注入方式**：执行前端构建（`npm run build`）时通过构建环境变量传入：
  - `APP_GIT_SHA`（未传时默认 `dev`）；
  - `APP_DEPLOYED_AT`（可选）。
- **产物输出**：`frontend/vite.config.ts` 中的 `injectDeployVersionPlugin` 会在构建期向 `dist/index.html` 的 `<head>` 注入以下元标签，随首页文件原子切换：
  ```html
  <meta name="app-git-sha" content="<APP_GIT_SHA>" />
  <meta name="app-deployed-at" content="<APP_DEPLOYED_AT>" />
  ```

---

## 3. 连接上限、超时与 SSE 断线恢复契约

- `gateway-server` 基于 **Axum 0.8 + Tokio** 原生异步运行时（`server/http_server/{mod,sse}.rs`）：收到 `SIGTERM`/`SIGINT` 后通过共享 `watch` 通道主动结束全部长连接 SSE（`/api/chat/events`、`/api/knowledge/events`、`/api/streams/{topic}`），在 `HTTP_GRACEFUL_DRAIN_SECS = 6s` 内排空在途请求并继续等待 RabbitMQ 消费者排空（上限 `10s`）后 `0` 退出；控制面重启时，独立运行的 `voice-media` 与 LiveKit SFU 通话链路不受影响。
- 前端对话流（基于 Redis Streams 与 `Last-Event-ID` 断线续传）与知识库事件流（重连收到 `ready` 重置退避、收到 `changed` 增量刷新列表）均已具备自动恢复能力。

---

## 4. 按发布动作划分的公网验收规则

前后端版本独立验收；纯前端发布时后端 `git_sha` 合法保留上一版本，反之亦然：

| 发布动作 | 必须通过的公网验收条件 |
| :--- | :--- |
| `backend` | `GET /health` 返回 HTTP `200` 且 `git_sha` 等于目标 SHA；建议同步校验 `GET /health/ready` 返回 HTTP `200` |
| `frontend` | 首页 `index.html` 中 `<meta name="app-git-sha">` 等于目标 SHA，入口脚本可正常下载，且浏览器可实际渲染登录页 |
| `frontend, backend` / `all` | 上述 `backend` 与 `frontend` 验收条件全部通过 |
| `skip` | 无业务服务重启与静态切换，仅记录目标 SHA 已处理 |

---

## 5. 合并前本地门禁（本仓库负责）

每次向 `main` 合并前，发布侧必须先在本地通过以下校验：
- **Rust 核心后端测试与零告警门禁**：`RUSTFLAGS="-D warnings" cargo test --workspace`（确保 0 error、0 warning，全部单元测试与集成测试通过）；
- **Protobuf 与契约校验**：`make verify-contracts`（或直接使用 `protoc` 编译 `contracts/proto/**/*.proto`）；
- **前端类型、规范与单测检查**：`cd frontend && npx tsc -b && npx eslint src && npm test -- --run`（全部 0 错误且测试通过）；
- **一键全量校验**：`make verify`。
