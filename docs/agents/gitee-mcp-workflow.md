# Gitee MCP 全流程协作规范

通过仓库内置脚本 `scripts/gitee_mcp.py` 对接 Gitee 官方远程 MCP（`https://api.gitee.com/mcp`），实现跨账号、零依赖的分支切换、暂存提交、Issue、Pull Request、自动复核、合并与分支清理。

## 1. 令牌与连接约定

- **端点**：`https://api.gitee.com/mcp`（JSON-RPC 2.0，Streamable HTTP）。
- **令牌读取顺序**：`scripts/gitee_mcp.py` 内部自动依次读取环境变量 `GITEE_ACCESS_TOKEN` 与沙箱私有文件 `~/.config/gitee-mcp/token`（权限 `600`，位于仓库之外）。严禁将令牌写入仓库或在对话中回显。
- **禁止直连 OpenAPI v5**：沙箱直接访问 `https://gitee.com/api/v5/...` 会触发 403，所有 Gitee 写操作统一走 `scripts/gitee_mcp.py`。

## 2. 分支与提交铁律

- **Android 主分支 `android`**：本仓（`agent-react-android`）以 `android` 为长期主干分支。所有特性/修复分支均基于最新 `origin/android` 切出，向 `android` 提 PR 并合并（单次审核、单次发版），合并后自动清理远端与本地特性分支并快进同步本地 `android`（亦可直接使用 `python3 scripts/androidctl.py ship` 一键封装校验与合入）。
- **中文约定**：所有 commit 提交信息、Issue 标题与正文、PR 标题与正文统一使用**中文**，采用 Conventional Commits 前缀（如 `feat(rbac): ...`、`fix(frontend): ...`、`docs(agents): ...`）。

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
  "base": "android",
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
# 1. 切出工作分支（默认基于 android）
python3 scripts/gitee_mcp.py work-start --branch feat/xxx --from android --sync

# 2. 创建 Issue（正文先写入 /tmp/issue_body.md）
python3 scripts/gitee_mcp.py issue-create --title "fix: 修复 XXX" --body-file /tmp/issue_body.md

# 3. 暂存 + 提交 + 推送 + 建 PR + 复核 + 合并到 android + 删远端源分支 + 同步本地 android
python3 scripts/gitee_mcp.py pr-ship --branch feat/xxx --stage-all -m "feat(android): ..." --body-file /tmp/pr_body.md --base android --push --sync-base

# 4. 仅预览不写入
python3 scripts/gitee_mcp.py pr-ship --spec-file /tmp/ship.json --dry-run
```

## 4. `android` 主分支合并与 CI 自动发版协议

本仓主分支为 **`android`**，不使用服务端的 `[deploy: ...]` 提交标签；合入 `android` 后由 `.github/workflows/android-build.yml` 自动完成云端固定签名打包与预发布：

- **标准合并与发版链路**：
  - 优先使用仓库内置的统一 CLI `python3 scripts/androidctl.py ship`（或 `scripts/gitee_mcp.py pr-ship --base android --push --sync-base`）合并至 `android`。
  - 推送至 Gitee `origin/android`（或直接推送 GitHub `android`）后，触发 GitHub Actions `android-build.yml`：`sync-from-gitee` 同步分支 → 执行 `./gradlew testDebugUnitTest` 与固定签名 `:app:assembleRelease` → 发布至 `android-dev` Pre-release 并回调服务端更新版本信息。
- **CI 查询与线上版本检查**：
  - 使用 `python3 scripts/androidctl.py ci-status` / `ci-log` / `ci-wait` / `ci-rerun` 跟踪构建，使用 `python3 scripts/androidctl.py ota-check` 校验线上 `/api/app/android-release/latest`。

## 5. 零弹窗与安全红线

- **先本地全绿、再远端发版**：`./gradlew testDebugUnitTest --stacktrace` 与 `./gradlew :app:compileDebugKotlin --stacktrace` 必须先单独在本地跑通，**禁止**把未验证测试和 `pr-ship` 拼在同一条命令里。
- **不在 Shell 里拼接凭证或破坏性 Git 参数**：推送走 `pr-ship --push`（瞬时 `http.extraheader`），禁止 `TOKEN=$(cat ...)`、`git reset --hard`、`git branch -D`、`git push --force`。
- **链接展示**：面向用户展示 Gitee PR / Issue 链接时，放入纯文本 `text` 代码块，防止聊天界面改写链接。
