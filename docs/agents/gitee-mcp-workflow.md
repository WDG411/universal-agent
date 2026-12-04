# Gitee MCP 全流程协作规范

通过仓库内置脚本 `scripts/gitee_mcp.py` 对接 Gitee 官方远程 MCP（`https://api.gitee.com/mcp`），实现跨账号、零依赖的 Issue、Pull Request、自动复核、合并与分支清理。

## 1. 令牌与连接约定

- **端点**：`https://api.gitee.com/mcp`（JSON-RPC 2.0，Streamable HTTP）。
- **令牌读取顺序**：`scripts/gitee_mcp.py` 内部自动依次读取环境变量 `GITEE_ACCESS_TOKEN` 与沙箱私有文件 `~/.config/gitee-mcp/token`（权限 `600`，位于仓库之外）。严禁将令牌写入仓库或在对话中回显。
- **禁止直连 OpenAPI v5**：沙箱直接访问 `https://gitee.com/api/v5/...` 会触发 403，所有 Gitee 写操作统一走 `scripts/gitee_mcp.py`。

## 2. 分支与提交铁律

- **`main`**：线上生产发布分支。未经维护者明确指示「将 `dev` 合并到 `main` 上线」，严禁向 `main` 建 PR、合并或推送。
- **`dev`**：日常开发集成分支。所有新需求与修复分支均基于最新 `origin/dev` 切出，日常 PR 的 `base` 必须固定为 `dev`。
- **中文约定**：所有 `git commit` 提交信息、Issue 标题与正文、PR 标题与正文统一使用**中文**，采用 Conventional Commits 前缀（如 `feat(rbac): ...`、`fix(security): ...`、`docs(agents): ...`）。

## 3. 一站式脚本用法

在仓库根目录执行（自动从 `git origin` 与当前分支解析 `owner`/`repo`/`head`）：

```bash
# 1. 创建 Issue（正文先用文件工具写入 /tmp/issue_body.md）
python3 scripts/gitee_mcp.py issue-create --title "fix: 修复 XXX" --body-file /tmp/issue_body.md

# 2. 一站式发版到 dev（瞬时认证推送 + 幂等建 PR + 核对目标分支 + 合并 + 自动删远端源分支 + 安全快进同步本地 dev）
python3 scripts/gitee_mcp.py pr-ship --push --sync-base --title "feat(console): ..." --body-file /tmp/pr_body.md --base dev --issue IXXXX

# 3. 仅预览不写入
python3 scripts/gitee_mcp.py pr-ship --title "..." --body-file /tmp/pr_body.md --dry-run

# 4. 明确要求发布上线时，将 dev 合并至 main（保留 dev 分支）
python3 scripts/gitee_mcp.py release-main --title "release: 合并 dev 至 main 上线" --body-file /tmp/release_body.md
```

## 4. 低弹窗与安全红线

- **不在 Shell 里拼接凭证**：推送必须使用 `pr-ship --push`（脚本内部通过瞬时 `http.extraheader` 推送，不落盘临时脚本、不写 `.git/config`）。
- **禁用破坏性 Git 参数**：不使用 `git reset --hard`、`git branch -D`、`git push --force`；本地同步统一用 `--sync-base`（`git fetch` + `git merge --ff-only` + 安全 `git branch -d`）。
- **使用 `--body-file`**：PR / Issue 正文统一先写入临时文件再传入 `--body-file`，避免 Markdown 反引号触发 Shell 命令替换。
- **链接展示**：面向用户展示 Gitee PR / Issue 链接时，放入纯文本 `text` 代码块，防止聊天界面改写链接。
