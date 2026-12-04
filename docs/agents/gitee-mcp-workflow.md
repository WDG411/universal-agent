# Gitee MCP 全流程协作规范

通过 Gitee 官方远程 MCP（`https://api.gitee.com/mcp`）自动执行 Issue、Pull Request、审核与合并前，必须先通读本规范。

## 1. 连接与调用约定

- **端点**：`https://api.gitee.com/mcp`（JSON-RPC 2.0，Streamable HTTP）。
- **请求头**：
  - `Authorization: Bearer <GITEE_ACCESS_TOKEN>`（仅从运行时上下文或环境变量读取，严禁写入仓库文件或回显到对话日志）
  - `Content-Type: application/json`
  - `Accept: application/json, text/event-stream`
- 禁止在沙箱中直接请求 `https://gitee.com/api/v5/...`（会触发 Gitee nginx WAF 403），所有 Gitee API 动作统一通过 MCP `tools/call` 执行。

## 2. 分支与提交铁律

- **`main`**：线上生产发布分支。未经维护者明确指示「将 `dev` 合并到 `main` 上线」，严禁向 `main` 建 PR、合并或推送。
- **`dev`**：日常开发集成分支。所有新需求与修复分支均基于最新 `origin/dev` 切出，日常 PR 的 `base` 必须固定为 `dev`。
- **中文约定**：所有 `git commit` 提交信息、Issue 标题与正文、PR 标题与正文统一使用**中文**，采用 Conventional Commits 前缀（如 `feat(rbac): ...`、`fix(runs): ...`、`docs(agents): ...`）。

## 3. 一条龙标准流水线

1. **创建或关联 Issue**（按需）：调用 `create_issue`（`owner: "WDG411"`, `repo: "agent-react"`, `title`, `body`），记录返回的工单编号（区分大小写，不带 `#`）。
2. **开发与验证**：基于 `origin/dev` 切出特性分支，完成代码与文档改动，执行后端 `pytest` 与前端 `tsc -b` / `eslint` 门禁，使用中文提交信息提交并推送到远程特性分支。
3. **自动创建 PR**：调用 `create_pull`，必传 `owner`、`repo`、`title`、`head`（特性分支名）、`base: "dev"`、`body`（若有关联工单，传入 `issue` 字段）。
4. **自动复核**：调用 `get_pull_detail` 核对 `base.ref == "dev"`、`mergeable == true` 与变更范围，必要时调用 `manage_pull_review` 完成审查动作。
5. **自动合并与清理**：调用 `merge_pull`（`merge_method: "merge"`、`prune_source_branch: true`、`close_related_issue: true`），确认返回无错误后再向用户汇报 PR 编号与合并结果。

## 4. 常见防错检查

- 调用 `create_pull` 与 `merge_pull` 前二次核对目标分支为 `dev`，而非 `main`。
- 每次调用 MCP 后必须检查响应中的 `error` 与 `result.isError`，禁止忽略错误继续下一步。
- 面向用户展示 Gitee PR / Issue 链接时，放入纯文本 `text` 代码块中，避免聊天界面改写链接。
