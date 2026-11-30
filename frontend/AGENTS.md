# AGENTS.md — `learn-react`（前端应用）

本文件用于指导 AI 编码代理在 `d:\WorkSpace\learn-react` 中保持主流架构、严格类型安全与可验收的交付质量。
后端架构与完整接口契约（单一事实来源）见配套仓库：
- `d:\WorkSpace\learn-agent\docs\architecture.md`
- `d:\WorkSpace\learn-agent\docs\protocol.md`

---

## 1. 项目上下文与协作分工

- **定位**：通用 Agent 全栈项目的前端应用，承载多会话对话、流式输出、思考/工具执行可视化、HITL 人工介入交互以及可折叠的验收调试面板。
- **协作分工**：用户主要负责功能与体验**验收**，极少直接手写前端代码；AI 代理对前端代码整洁度、架构一致性和类型安全负全责。

---

## 2. 主流技术栈约定

- **框架与构建**：React 19 + TypeScript（`strict`）+ Vite 8（已初始化）
- **样式与组件**：Tailwind CSS + shadcn/ui + Lucide Icons
- **状态管理**：
  - **TanStack Query**：服务端持久数据（会话列表、历史消息、用户信息、元数据）
  - **Zustand**：客户端实时运行态（按 `threadId` 隔离的流式消息、运行状态、HITL 挂起态、`AbortController`、调试抽屉状态）
- **路由与内容渲染**：React Router + `react-markdown`（`remark-gfm` + 代码高亮）
- **路径别名与代理**：统一配置 `@/* -> src/*`，本地通过 Vite 将 `/api/*` 代理至后端 `http://127.0.0.1:8000`。

---

## 3. 目录结构与依赖铁律

采用 Feature-Based 分层架构：
- `src/app/`：应用入口壳层（`App.tsx`、`providers.tsx`、`router.tsx`、`AppLayout.tsx`）。
- `src/protocol/`：与后端完全对齐的通信契约（`api.ts`、`events.ts`），前端唯一协议入口。
- `src/shared/`：业务无关通用底座（`api/http.ts`、`api/sse.ts`、`components/ui/`、`lib/`、`config/`）。
- `src/features/`：按业务域高内聚拆分：
  - `auth/`：登录、注册、Token 持久化、路由守卫与 401 自动登出
  - `threads/`：会话列表、创建、重命名、删除
  - `chat/`：对话主视图、`store.ts`、纯函数事件归约器 `reducer.ts`、`useChatStream`
  - `execution/`：推理思考折叠块、工具调用卡片、节点执行进度条
  - `hitl/`：基于 `registry.ts`（`interrupt.kind -> Component`）的可扩展人工介入卡片
  - `inspector/`：可一键折叠的验收调试面板（原始 SSE 事件时间线 + Graph State 快照）
- `src/styles/`：全局样式与主题变量。

**强制依赖方向**：
1. `app -> features -> (protocol, shared)`
2. 禁止 `shared` 反向依赖 `features` 或 `app`。
3. 禁止 `features` 之间直接互相读写对方内部 Zustand store，跨特性协作通过 `protocol` 类型、受控 Props 或组合层完成。

---

## 4. 通信与编码硬规范

- **RPC 风格（无 `/v1`）**：所有请求路径固定 `/api/<模块>/<动作>`，**仅使用 `GET` 和 `POST`**（禁止 `PUT` / `PATCH` / `DELETE`）。
- **JWT 鉴权**：`shared/api/http.ts` 与 `shared/api/sse.ts` 统一自动注入 `Authorization: Bearer <token>`；遇到 `401` 自动清理登录态并引导重新登录。
- **POST-SSE 解析**：使用 `fetch` + `ReadableStream` + `AbortController` 解析 SSE（正确处理跨 chunk 粘包/半包），严禁使用仅支持 GET 的原生 `EventSource`。
- **零 `any` 契约**：`src/protocol/` 严禁使用 `any`；SSE 事件统一采用 TypeScript 判别联合类型（Discriminated Union），字段与后端保持 `snake_case`。
- **纯函数归约**：所有 SSE 事件必须经 `features/chat/reducer.ts` 纯函数归约到消息 Block 与运行态，严禁在 React 组件 `useEffect` 中零散拼接流式文本或直接操作复杂流状态。
- **HITL 开闭原则**：新增 `interrupt.kind` 交互形态时，在 `features/hitl/components/` 新增卡片并注册到 `features/hitl/registry.ts`，不修改主对话流逻辑；提交决策统一走 `POST /api/chat/resume` 并无缝接管后续 SSE 流。
- **验收友好**：`features/inspector/` 保持可一键展开/收起，且零侵入核心业务，方便用户逐阶段对照验证后端事件与状态。

---

## 5. 交付前强制验收门禁

每次修改前端代码后、交付用户验收前，必须执行并确保全部通过：
1. `npm run lint`（ESLint 无报错）
2. `npm run build`（`tsc -b && vite build` 严格类型检查与构建通过）
