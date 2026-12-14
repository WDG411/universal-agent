# Gitee MCP 全流程协作规范

通过仓库内置脚本 `scripts/gitee_mcp.py` 对接 Gitee 官方远程 MCP（`https://api.gitee.com/mcp`），实现跨账号、零依赖的状态查询、分支切换、暂存提交、Issue、Pull Request、自动复核、合并、分支清理与可选 GitHub 镜像同步。

## 1. 令牌与连接约定

- **端点**：`https://api.gitee.com/mcp`（JSON-RPC 2.0，Streamable HTTP）。
- **令牌读取顺序**：`scripts/gitee_mcp.py` 内部自动依次读取环境变量 `GITEE_ACCESS_TOKEN` 与沙箱私有文件 `~/.config/gitee-mcp/token`（权限 `600`，位于仓库之外）。严禁将令牌写入仓库或在对话中回显。
- **禁止直连 OpenAPI v5**：沙箱直接访问 `https://gitee.com/api/v5/...` 会触发 403，所有 Gitee 写操作统一走 `scripts/gitee_mcp.py`。

## 2. 分支与提交铁律

- **单一主干 `main`**：不再使用 `dev` 分支。所有特性/修复分支均基于最新 `origin/main` 切出，直接向 `main` 提 PR 并合并（单次审核、单次发版），合并后自动清理远端与本地特性分支并快进同步本地 `main`。
- **中文约定**：所有 commit 提交信息、Issue 标题与正文、PR 标题与正文统一使用**中文**，采用 Conventional Commits 前缀（如 `feat(rbac): ...`、`fix(frontend): ...`、`docs(agents): ...`）。

## 3. 辅助脚本用法（可选）

日常开发可直接使用标准 `git` 命令配合 Gitee MCP，也可按需使用 `scripts/gitee_mcp.py` 一站式完成分支切换、提交、推送、建 PR、合并与镜像同步。

### 方式一：JSON 清单协议（默认 `.agent-tmp/ship.json`）
如需批量声明 PR 元数据，可写入已忽略的 `.agent-tmp/ship.json`（脚本提交前会校验合法字段并拦截 `commit_message` 等错键）：

```json
{
  "branch": "feat/example",
  "stage": ["ALL"],
  "message": "feat(mod): 本次中文提交说明",
  "title": "feat(mod): 本次中文 PR 标题（可省略，默认复用 message）",
  "body": "## 变更说明\n...",
  "base": "main",
  "deploy": "auto",
  "issue": null,
  "push": true,
  "sync_base": true,
  "mirror_github": false
}
```

- `mirror_github`（可选布尔值，默认 `false`）：合并至 `main` 且同步本地主干后，是否自动将最新 `main` 镜像推送至已配置的 GitHub CI 仓库（也可单独执行 `python3 scripts/gitee_mcp.py mirror-github` 手动触发镜像）。

然后只跑一句干净命令完成全流程（未传 `--spec-file` 时自动读取 `.agent-tmp/ship.json`）：

```bash
python3 scripts/gitee_mcp.py pr-ship
```

### 方式二：只读查询与 CLI 参数协议
```bash
# 0. 只读查看当前分支、工作区状态与最近 5 条提交 / PR 详情 / Issue 评论
python3 scripts/gitee_mcp.py repo-status
python3 scripts/gitee_mcp.py pr-detail --number 123
python3 scripts/gitee_mcp.py issue-comments --number I12345

# 1. 切出工作分支（默认基于 main）
python3 scripts/gitee_mcp.py work-start --branch feat/xxx --from main --sync

# 2. 创建 Issue（正文先写入 .agent-tmp/issue_body.md）
python3 scripts/gitee_mcp.py issue-create --title "fix: 修复 XXX" --body-file .agent-tmp/issue_body.md

# 3. 暂存 + 提交 + 推送 + 建 PR + 复核 + 合并到 main + 删远端源分支 + 同步本地 main（可附加 --mirror-github）
python3 scripts/gitee_mcp.py pr-ship --branch feat/xxx --stage-all -m "feat(console): ..." --body-file .agent-tmp/pr_body.md --deploy auto --push --sync-base --mirror-github

# 4. 仅预览不写入
python3 scripts/gitee_mcp.py pr-ship --dry-run

# 5. 单独同步本地 main 至 GitHub 镜像仓库
python3 scripts/gitee_mcp.py mirror-github
```

## 4. `main` 合并与 Webhook 部署指令协议（v1）

向 `main` 合并时，`pr-ship` 会自动把经过校验的 `[deploy: ...]` 标签写入最终落在 `main` 上的合并提交标题（且 v1 固定使用 `--merge-method merge`，防止 `squash`/`rebase` 改写提交消息）。

- **允许动作白名单**：
  - `skip`：仅同步 Git 对象并记录已处理的 SHA，不重启线上业务服务（用于纯文档、脚本或联调）。
  - `auto`（默认）：由部署端按「最近一次成功部署版本 → 目标 SHA」的文件 diff 自动推导动作。
  - `migrate`、`frontend`、`backend`：按需显式指定单步或多步（逗号分隔，如 `"deploy": "migrate, backend"`）。
  - `seed`：显式执行私有基线种子（`auto` 与 `all` 均不包含它）。
  - `all`：等价于 `migrate, frontend, backend`（不包含 `seed`）。
- **合并前强校验**：
  - `auto` 和 `skip` 只能单独使用，不可与其他动作混写。
  - 拒绝未知动作、空动作，以及在 `--title` 中手动重复书写 `[deploy: ...]`。

## 5. 验证与安全红线

- **沙箱全绿、禁止在 Dell 宿主机编译**：严禁在 Dell 生产宿主机执行编译；须在独立沙箱环境运行 `make verify`（或 `make verify-rust` / `make verify-frontend`）确保全绿后，再推送、合并 PR 并由 GitHub Actions 构建发版。
- **凭据与破坏性操作防护**：禁止在命令行中读取 token 文件或把 token 拼入 URL；避免未经确认执行 `git reset --hard`、`git branch -D`、`git push --force`。
- **链接展示**：面向用户展示 Gitee PR / Issue 链接时，放入纯文本 `text` 代码块，防止聊天界面改写链接。

## 6. Issue 分流标签规范

处理 Gitee Issue 分流时，按以下标签映射使用（应用前检查仓库已有标签，缺失时先创建）：

| 分流标签 | 含义 |
| --- | --- |
| `needs-triage` | 等待维护者评估 |
| `needs-info` | 等待提出者补充信息 |
| `ready-for-agent` | 需求明确，可由代理执行 |
| `ready-for-human` | 需要人工处理 |
| `wontfix` | 已决定关闭此请求 |
