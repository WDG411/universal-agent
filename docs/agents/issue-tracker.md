# Gitee Issues 工作流

工单和规格保存在 [WDG411/agent-react 的 Gitee Issues](https://gitee.com/WDG411/agent-react/issues)。

## 读取与发布

- 使用 Gitee 工具，传入 `owner: WDG411` 和 `repo: agent-react`。Issue 编号区分大小写，工具参数 `number` 使用原编号，省略显示时使用的 `#`。
- 查找工单时使用 `list_repo_issues`，将 `filter` 设为 `all` 以覆盖整个仓库，并按任务选择状态和分页。读取指定工单用 `get_repo_issue_detail`，读取讨论用 `list_comments` 并将 `resource_type` 设为 `issue`。
- 发布规格或工单时使用 `create_issue`，每张工单单独创建。修改工单用 `update_issue`，追加讨论用 `create_comment` 并将 `resource_type` 设为 `issue`。面向用户引用工单时使用 Gitee 返回的 `html_url`。
- 分流队列只读取 Issue。应用分流标签时，读取[标签映射](triage-labels.md)，保留工单上与本次分流无关的标签。

## 父子工单与依赖

- 子工单正文用 `Part of` 链接父工单，父工单正文用任务列表链接子工单。
- 按依赖顺序先建阻塞工单。被阻塞的工单在正文 `Blocked by` 下记录阻塞工单的链接。所有阻塞工单关闭后，该工单才可领取。
- `wayfinder` 将地图和其子工单保存为 Gitee Issues，使用相同的父子和依赖链接。用分配人记录领取状态，完成时把结论记入子工单，再将摘要和链接补入地图的决策记录。
