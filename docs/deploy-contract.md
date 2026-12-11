# 对外发布契约（Deploy Contract）

本文档定义 `agent-react` 业务仓库与外部自动化部署系统之间**最小化、脱敏的公开接口契约**。  
本仓库仅维护应用代码、自动化门禁与下述契约接口；服务器拓扑、内网中继、重试队列、告警通道、Nginx / systemd 模板及灾备手册均由独立的私有运维仓库维护，不写入本公开仓库。

---

## 1. 主干提交与 `[deploy: ...]` 指令标签

所有发布均通过基于 `main` 分支的 Pull Request 使用 **`merge`** 方式合入（禁止 `squash` / `rebase` 改写提交标题），并由 `scripts/gitee_mcp.py` 在合并前校验并自动追加 `[deploy: <actions>]` 标签至最终合并提交标题。

- **匹配正则**：`\[deploy:\s*([a-z0-9_,\s-]+)\]`（每次 `main` 合并提交仅允许出现 1 个标签）。
- **允许动作白名单**：

| 动作 | 语义 | 组合规则 |
| :--- | :--- | :--- |
| `skip` | 仅同步 Git 对象并记录已处理的 SHA；不构建、不迁移、不重启业务服务 | **仅可单独使用** |
| `auto` | 默认动作；由部署端对比「上次成功部署 SHA → 目标 SHA」的文件变更自动推导动作 | **仅可单独使用** |
| `pip` | 同步 Python 依赖（`backend/requirements.txt`）；有变更时随 `backend` 切换生效 | 可多选组合 |
| `migrate` | 备份数据库后执行编号增量迁移（`python3 scripts/db_migrate.py up`） | 可多选组合 |
| `frontend` | 使用 Node.js 22.13+（22.x）构建前端静态产物并原子切换 | 可多选组合 |
| `backend` | 切换后端版本并同时重启 API 与 Worker 服务 | 可多选组合 |
| `all` | 等价于 `pip, migrate, frontend, backend`（不包含 `seed`） | 可与 `seed` 组合 |
| `seed` | 显式执行私有系统基线种子（`scripts/db_seed.py`，先 `--dry-run` 再备份执行）；`auto` 与 `all` 均不包含它 | 显式指定 |

---

## 2. 版本注入与健康探针契约

为区分代码版本与产物哈希（例如仅改动后端或文档时前端 JS 文件名不变），前后端各自独立注入目标提交 SHA，并在切流时原子生效。

### 2.1 后端运行时注入与探针
- **注入方式**：部署端在启动后端进程（`python -m app.main`）时通过运行环境注入：
  - `APP_GIT_SHA`：目标提交完整或短 SHA；
  - `APP_DEPLOYED_AT`：本次部署时间戳（ISO 8601，可选）。
- **存活探针**：`GET /health`（免鉴权，轻量无外部 I/O）固定返回：
  ```json
  {
    "status": "ok",
    "git_sha": "<APP_GIT_SHA 或 null>",
    "deployed_at": "<APP_DEPLOYED_AT 或 null>"
  }
  ```
- **全量依赖就绪探针**：`GET /health/ready`（免鉴权，并发实测 PostgreSQL、Redis、MinIO、Milvus，单项 3 秒超时）：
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
  - `APP_GIT_SHA`（或 `VITE_APP_GIT_SHA`，未传时默认 `dev`）；
  - `APP_DEPLOYED_AT`（或 `VITE_APP_DEPLOYED_AT`，可选）。
- **产物输出**：`frontend/vite.config.ts` 中的 `injectDeployVersionPlugin` 会在构建期向 `dist/index.html` 的 `<head>` 注入以下元标签，随首页文件原子切换：
  ```html
  <meta name="app-git-sha" content="<APP_GIT_SHA>" />
  <meta name="app-deployed-at" content="<APP_DEPLOYED_AT>" />
  ```

---

## 3. 进程优雅停机契约（SSE 长连接收尾）

由于应用存在对话流与知识库入库事件两条 SSE 长连接，`backend/app/main.py` 在 `uvicorn.run(...)` 中显式配置了：

```python
timeout_graceful_shutdown=5
```

- 收到停机信号后，最多等待 5 秒收尾活跃连接，随后强制结束空闲/长连接，防止重启阶段阻塞超时。
- 前端对话流（基于 `Last-Event-ID` 断线续传）与知识库事件流（重连收到 `ready` 重置退避、收到 `changed` 增量刷新列表）均已具备自动恢复能力。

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
- **后端内部导包与分层边界静态门禁**：`pytest backend/tests/test_internal_imports.py`（AST 校验 `backend/app/` 下全部 `app.*` 及相对导入的模块与符号存在性，以及单向分层依赖边界）；
- **数据库与 ORM 对齐门禁**：`pytest backend/tests/test_db_orm_alignment.py` 与本次改动关联单测；
- **前端类型与规范检查**：`npx tsc -b` 与 `npx eslint src` 均 0 错误。
