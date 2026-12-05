# Gitee MCP 全流程协作规范

通过仓库内置脚本 `scripts/gitee_mcp.py` 对接 Gitee 官方远程 MCP（`https://api.gitee.com/mcp`），实现跨账号、零依赖的分支切换、暂存提交、Issue、Pull Request、自动复核、合并与分支清理。

## 1. 令牌与连接约定

- **端点**：`https://api.gitee.com/mcp`（JSON-RPC 2.0，Streamable HTTP）。
- **令牌读取顺序**：`scripts/gitee_mcp.py` 内部自动依次读取环境变量 `GITEE_ACCESS_TOKEN` 与沙箱私有文件 `~/.config/gitee-mcp/token`（权限 `600`，位于仓库之外）。严禁将令牌写入仓库或在对话中回显。
- **禁止直连 OpenAPI v5**：沙箱直接访问 `https://gitee.com/api/v5/...` 会触发 403，所有 Gitee 写操作统一走 `scripts/gitee_mcp.py`。

## 2. 分支与提交铁律

- **`main`**：线上生产发布分支。未经维护者明确指示「将 `dev` 合并到 `main` 上线」，严禁向 `main` 建 PR、合并或推送。
- **`dev`**：日常开发集成分支。所有新需求与修复分支均基于最新 `origin/dev` 切出，日常 PR 的 `base` 必须固定为 `dev`。
- **中文约定**：所有 commit 提交信息、Issue 标题与正文、PR 标题与正文统一使用**中文**，采用 Conventional Commits 前缀（如 `feat(rbac): ...`、`fix(security): ...`、`docs(agents): ...`）。

## 3. 一站式脚本协议（命令行零 `git` 关键字）

### 方式一：JSON 清单协议（推荐）
先用内置文件工具写入 `/tmp/ship.json`：

```json
{
  "branch": "feat/example",
  "stage": ["ALL"],
  "message": "feat(mod): 本次中文提交说明",
  "title": "feat(mod): 本次中文 PR 标题（可省略，默认复用 message）",
  "body": "## 变更说明\n...",
  "base": "dev",
  "issue": null,
  "push": true,
  "sync_base": true
}
```

然后只跑一句干净命令完成全流程：

```bash
python3 scripts/gitee_mcp.py pr-ship --spec-file /tmp/ship.json
```

### 方式二：CLI 参数协议
```bash
# 1. 切出工作分支
python3 scripts/gitee_mcp.py work-start --branch feat/xxx --from dev

# 2. 创建 Issue（正文先写入 /tmp/issue_body.md）
python3 scripts/gitee_mcp.py issue-create --title "fix: 修复 XXX" --body-file /tmp/issue_body.md

# 3. 暂存 + 提交 + 推送 + 建 PR + 复核 + 合并 + 删远端源分支 + 同步本地 dev
python3 scripts/gitee_mcp.py pr-ship --branch feat/xxx --stage-all -m "feat(console): ..." --body-file /tmp/pr_body.md --base dev --push --sync-base

# 4. 仅预览不写入
python3 scripts/gitee_mcp.py pr-ship --spec-file /tmp/ship.json --dry-run

# 5. 明确要求发布上线时，将 dev 合并至 main（保留 dev 分支，默认附带 [deploy: auto]）
python3 scripts/gitee_mcp.py release-main --title "release: 合并 dev 至 main 上线" --deploy auto --body-file /tmp/release_body.md
```

## 4. `release-main` 与 Webhook 部署指令协议（v1）

向 `main` 发布时，`release-main` 会自动把经过校验的 `[deploy: ...]` 标签写入最终落在 `main` 上的合并提交标题（且 v1 固定使用 `--merge-method merge`，防止 `squash`/`rebase` 改写提交消息）。

- **允许动作白名单**：
  - `skip`：仅同步 Git 对象并记录已处理的 SHA，不重启线上业务服务（用于纯文档、脚本或首次联调）。
  - `auto`（默认）：由部署端按「最近一次成功部署版本 → 目标 SHA」的文件 diff 自动推导动作。
  - `pip`、`migrate`、`frontend`、`backend`：按需显式指定单步或多步（逗号分隔，如 `--deploy "pip, backend"`）。
  - `seed`：显式执行私有基线种子（`auto` 与 `all` 均不包含它）。
  - `all`：等价于 `pip, migrate, frontend, backend`（不包含 `seed`）。
- **合并前强校验**：
  - `auto` 和 `skip` 只能单独使用，不可与其他动作混写。
  - 拒绝未知动作、空动作，以及在 `--title` 中手动重复书写 `[deploy: ...]`。
- **首次联调验收命令**（生产零变更）：
  ```bash
  python3 scripts/gitee_mcp.py release-main --title "release: Webhook 首次联调验收" --deploy skip
  ```
  验证链路：合并提交标题带 `[deploy: skip]` → Gitee 推送至 `https://agent.wdg.ccwu.cc:8444/hooks/deploy` → HMAC-SHA256 验签通过 → 日志 `after` 与合并 SHA 一致 → 业务服务零重启。

## 5. 零弹窗与安全红线

- **先本地全绿、再远端发版**：`pytest` / `tsc -b` / `eslint` 必须先单独在本地跑通，**禁止**把未验证测试和 `pr-ship` 拼在同一条命令里。
- **不在 Shell 里拼接凭证或破坏性 Git 参数**：推送走 `pr-ship --push`（瞬时 `http.extraheader`），禁止 `TOKEN=$(cat ...)`、`git reset --hard`、`git branch -D`、`git push --force`。
- **链接展示**：面向用户展示 Gitee PR / Issue 链接时，放入纯文本 `text` 代码块，防止聊天界面改写链接。
