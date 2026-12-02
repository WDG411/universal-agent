// 纯函数归约会话快照和 SSE。正文、进度、工具与人工等待使用独立数据字段。

import type { MessageItem, ThreadMessagesResponse } from '@/protocol/api';  // 复用前后端互通的数据契约。
import type { AgentSseEvent, InterruptPayload } from '@/protocol/events';  // 复用前后端互通的数据契约。

export type ChatRunStatus = 'idle' | 'streaming' | 'interrupted' | 'error';  // 定义 ChatRunStatus 所使用的字段或可选类型。

export interface CompletedReply {
  runId: string;
  messageId: string;
}

export interface ThreadChatRuntime {  // 定义 ThreadChatRuntime 所使用的字段或可选类型。
  completedReply?: CompletedReply;
  hydrated: boolean;  // 记录历史快照是否已加载。
  messages: MessageItem[];  // 记录按时间排列的消息。
  status: ChatRunStatus;  // 记录当前执行或资源状态。
  activeRunId: string | null;  // 记录用来过滤过期 SSE 的执行 ID。
  activeTasks: { id: string; node: string }[];  // 记录当前尚未结束的图任务。
  pendingInterrupt: InterruptPayload | null;  // 记录尚待用户决定的 HITL 卡片。
  errorMessage: string | null;  // 记录面向用户的错误提示。
}  // 会话运行状态字段定义结束。

export function createInitialThreadRuntime(): ThreadChatRuntime {  // 声明 createInitialThreadRuntime 的调用入口及其输入约定。
  return {  // 返回这一分支计算出的对象。
    hydrated: false,  // 记录历史快照是否已加载。
    messages: [],  // 记录按时间排列的消息。
    status: 'idle',  // 记录当前执行或资源状态。
    activeRunId: null,  // 记录用来过滤过期 SSE 的执行 ID。
    activeTasks: [],  // 记录当前尚未结束的图任务。
    pendingInterrupt: null,  // 记录尚待用户决定的 HITL 卡片。
    errorMessage: null,  // 记录面向用户的错误提示。
  };  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 空视图复用同一个稳定引用，避免 Zustand 选择器持续生成新结果。
export const EMPTY_THREAD_RUNTIME: ThreadChatRuntime = Object.freeze(  // 补全当前数据结构或表达式的这一项。
  createInitialThreadRuntime(),  // 执行 createInitialThreadRuntime，更新或消费当前数据。
);  // 结束或衔接当前声明、表达式或组件参数。

// 流式运行期间优先保留实时进度，防止较旧的服务端请求覆盖当前状态。
export function hydrateThreadRuntime(  // 用检查点历史回填会话，保留仍在流式更新的运行。
  current: ThreadChatRuntime,  // 提供 current 的值或类型约束。
  response: ThreadMessagesResponse,  // 提供 response 的值或类型约束。
): ThreadChatRuntime {  // 补全当前数据结构或表达式的这一项。
  if (current.status === 'streaming') {  // 仅在当前条件满足时执行后续逻辑。
    return current;  // 保留正在进行的事件流，忽略尚未包含当前轮的历史快照。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return {  // 返回这一分支计算出的对象。
    ...current,  // 展开已有属性，供当前对象或组件复用。
    hydrated: true,  // 记录历史快照是否已加载。
    messages: response.messages,  // 记录按时间排列的消息。
    pendingInterrupt: response.pending_interrupt,  // 记录尚待用户决定的 HITL 卡片。
    status: response.pending_interrupt ? 'interrupted' : 'idle',  // 记录当前执行或资源状态。
    errorMessage: null,  // 记录面向用户的错误提示。
  };  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 开始执行即显示用户消息，完成后从后端历史校正。
export function appendOptimisticUserMessage(  // 声明 appendOptimisticUserMessage 的调用入口及其输入约定。
  state: ThreadChatRuntime,  // 记录上一步的运行快照。
  content: string,  // 记录面向用户的正文或流片段。
): ThreadChatRuntime {  // 补全当前数据结构或表达式的这一项。
  const userMessage: MessageItem = {  // 先在界面乐观插入用户消息，完成后会从历史对齐。
    id: `local-user-${Date.now()}`,  // 先分配本地 ID，待从服务端加载历史时对齐。
    role: 'user',  // 将这条乐观占位渲染为用户消息。
    content,  // 补全当前数据结构或表达式的这一项。
    tool_calls: [],  // 提供 tool_calls 的值或类型约束。
  };  // 结束或衔接当前声明、表达式或组件参数。
  return {  // 返回这一分支计算出的对象。
    ...state,  // 展开已有属性，供当前对象或组件复用。
    messages: [...state.messages, userMessage],  // 记录按时间排列的消息。
    status: 'streaming',  // 记录当前执行或资源状态。
    errorMessage: null,  // 记录面向用户的错误提示。
  };  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 工具或正文分片可以先于完整消息到达，按消息 ID 建立可补写占位。
function ensureAssistantMessage(  // 声明 ensureAssistantMessage 的调用入口及其输入约定。
  messages: MessageItem[],  // 记录按时间排列的消息。
  messageId: string,  // 记录正文或工具所属的消息 ID。
): { list: MessageItem[]; index: number } {  // 补全当前数据结构或表达式的这一项。
  const existingIdx = messages.findIndex((m) => m.id === messageId);  // 计算或保存 existingIdx。
  if (existingIdx >= 0) {  // 仅在当前条件满足时执行后续逻辑。
    return { list: [...messages], index: existingIdx };  // 返回这一分支计算出的对象。
  }  // 结束或衔接当前声明、表达式或组件参数。
  const created: MessageItem = {  // 计算或保存 created。
    id: messageId,  // 提供 id 的值或类型约束。
    role: 'assistant',  // 将占位渲染为待补齐的助手消息。
    content: '',  // 记录面向用户的正文或流片段。
    reasoning: '',  // 提供 reasoning 的值或类型约束。
    tool_calls: [],  // 提供 tool_calls 的值或类型约束。
  };  // 结束或衔接当前声明、表达式或组件参数。
  return { list: [...messages, created], index: messages.length };  // 返回这一分支计算出的对象。
}  // 结束或衔接当前声明、表达式或组件参数。

// 先依据执行标识隔离旧事件，再更新不同类型对应的状态字段。
export function applySseEvent(  // 按事件类型归约对话状态，前置校验用于隔离旧执行。
  state: ThreadChatRuntime,  // 记录上一步的运行快照。
  sseEvent: AgentSseEvent,  // 记录服务端推送的当前 SSE 事件。
): ThreadChatRuntime {  // 补全当前数据结构或表达式的这一项。
  if (  // 仅在当前条件满足时执行后续逻辑。
    sseEvent.event !== 'run_start' &&  // 补全当前数据结构或表达式的这一项。
    sseEvent.event !== 'thread_title' &&  // 补全当前数据结构或表达式的这一项。
    state.activeRunId !== null &&  // 补全当前数据结构或表达式的这一项。
    sseEvent.data.run_id !== state.activeRunId  // 补全当前数据结构或表达式的这一项。
  ) {  // 补全当前数据结构或表达式的这一项。
    return state;  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。

  switch (sseEvent.event) {  // 按事件名称或状态选择处理分支。
    // 用新执行 ID 初始化当前流并清掉前次遗留的等待标志。
    case 'run_start':  // 记录新执行并初始化可用状态。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        status: 'streaming',  // 记录当前执行或资源状态。
        activeRunId: sseEvent.data.run_id,  // 记录用来过滤过期 SSE 的执行 ID。
        activeTasks: [],  // 记录当前尚未结束的图任务。
        pendingInterrupt: null,  // 记录尚待用户决定的 HITL 卡片。
        errorMessage: null,  // 记录面向用户的错误提示。
      };  // 结束或衔接当前声明、表达式或组件参数。

    case 'node_start': {  // 处理 node_start 状态对应的分支。
      const { task_id, node } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      const id = task_id ?? node;  // 优先以唯一任务 ID 区分同名节点，缺失时用节点名。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        activeTasks: [...state.activeTasks.filter((task) => task.id !== id), { id, node }],  // 记录当前尚未结束的图任务。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    case 'node_end': {  // 处理 node_end 状态对应的分支。
      const { task_id, node } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        activeTasks: state.activeTasks.filter((task) => task.id !== (task_id ?? node)),  // 记录当前尚未结束的图任务。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    // provisional 分片供检查器，进入对话的增量才合并到正文。
    case 'token': {  // 处理属于正文或调试区域的增量片段。
      if (sseEvent.data.provisional) return state;  // 仅在当前条件满足时执行后续逻辑。
      const { message_id, content, reasoning } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      const { list, index } = ensureAssistantMessage(state.messages, message_id);  // 补全当前数据结构或表达式的这一项。
      const target = list[index];  // 计算或保存配置代理实际连接的后端地址。
      list[index] = {  // 补全当前数据结构或表达式的这一项。
        ...target,  // 展开已有属性，供当前对象或组件复用。
        content: target.content + content,  // 记录面向用户的正文或流片段。
        reasoning: (target.reasoning ?? '') + (reasoning ?? ''),  // 提供 reasoning 的值或类型约束。
      };  // 结束或衔接当前声明、表达式或组件参数。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        messages: list,  // 记录按时间排列的消息。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    // 正式答案覆盖相同消息 ID 的占位正文。
    case 'answer': {  // 发布完整回答并收起本轮执行过程。
      const { message_id, content } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      const { list, index } = ensureAssistantMessage(state.messages, message_id);  // 补全当前数据结构或表达式的这一项。
      list[index] = { ...list[index], content };  // 补全当前数据结构或表达式的这一项。
      return { ...state, messages: list };  // 返回这一分支计算出的对象。
    }  // 结束或衔接当前声明、表达式或组件参数。

    // 使用进度 ID 去重，并写到可回看的过程字段。
    case 'progress': {  // 记录可回看的用户可见执行进度。
      const { message_id, progress_id, text } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      const { list, index } = ensureAssistantMessage(state.messages, message_id);  // 补全当前数据结构或表达式的这一项。
      const target = list[index];  // 计算或保存配置代理实际连接的后端地址。
      const progress = target.progress ?? [];  // 计算或保存 progress。
      if (progress.some((item) => item.progress_id === progress_id)) return state;  // 仅在当前条件满足时执行后续逻辑。
      list[index] = { ...target, progress: [...progress, { progress_id, text }] };  // 补全当前数据结构或表达式的这一项。
      return { ...state, messages: list };  // 返回这一分支计算出的对象。
    }  // 结束或衔接当前声明、表达式或组件参数。

    // 审核撤回的草稿通过消息 ID 从历史视图移除。
    case 'message_remove': {  // 撤回审核未通过的消息草稿。
      const { message_id } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        messages: state.messages.filter((m) => m.id !== message_id),  // 记录按时间排列的消息。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    // 先建立工具调用记录，结果异步到达时再回填。
    case 'tool_call': {  // 按工具调用 ID 记录输入和待执行状态。
      const { run_id, message_id, tool_call_id, name, args } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      const last = state.messages[state.messages.length - 1];  // 计算或保存 last。
      const targetId = message_id ?? (last?.role === 'assistant' ? last.id : `run-assistant-${run_id}`);  // 计算或保存 targetId。
      const { list, index } = ensureAssistantMessage(state.messages, targetId);  // 补全当前数据结构或表达式的这一项。
      const target = list[index];  // 计算或保存配置代理实际连接的后端地址。
      if (target.tool_calls.some((tc) => tc.tool_call_id === tool_call_id)) {  // 仅在当前条件满足时执行后续逻辑。
        return state;  // 以当前分支的结果结束本步骤。
      }  // 结束或衔接当前声明、表达式或组件参数。
      list[index] = {  // 补全当前数据结构或表达式的这一项。
        ...target,  // 展开已有属性，供当前对象或组件复用。
        tool_calls: [  // 提供 tool_calls 的值或类型约束。
          ...target.tool_calls,  // 展开已有属性，供当前对象或组件复用。
          {  // 结束或衔接当前声明、表达式或组件参数。
            tool_call_id,  // 补全当前数据结构或表达式的这一项。
            name,  // 补全当前数据结构或表达式的这一项。
            args,  // 补全当前数据结构或表达式的这一项。
            output: null,  // 提供 output 的值或类型约束。
            is_error: false,  // 提供 is_error 的值或类型约束。
          },  // 结束或衔接当前声明、表达式或组件参数。
        ],  // 结束或衔接当前声明、表达式或组件参数。
      };  // 结束或衔接当前声明、表达式或组件参数。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        messages: list,  // 记录按时间排列的消息。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    // 按工具调用 ID 接上输出、错误状态和引用快照。
    case 'tool_result': {  // 合并工具输出、来源证据及失败标记。
      const { tool_call_id, output, is_error, sources } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      const nextMessages = state.messages.map((msg) => {  // 计算或保存 nextMessages。
        if (!msg.tool_calls.some((tc) => tc.tool_call_id === tool_call_id)) {  // 仅在当前条件满足时执行后续逻辑。
          return msg;  // 以当前分支的结果结束本步骤。
        }  // 结束或衔接当前声明、表达式或组件参数。
        return {  // 返回这一分支计算出的对象。
          ...msg,  // 展开已有属性，供当前对象或组件复用。
          tool_calls: msg.tool_calls.map((tc) =>  // 提供 tool_calls 的值或类型约束。
            tc.tool_call_id === tool_call_id ? { ...tc, output, is_error, sources } : tc,  // 补全当前数据结构或表达式的这一项。
          ),  // 结束或衔接当前声明、表达式或组件参数。
        };  // 结束或衔接当前声明、表达式或组件参数。
      });  // 结束或衔接当前声明、表达式或组件参数。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        messages: nextMessages,  // 记录按时间排列的消息。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    // 保存人工输入上下文，暂停当前会话直到决策。
    case 'interrupt': {  // 停住执行并展示人工交互表单。
      const { interrupt_id, kind, title, description, payload } = sseEvent.data;  // 补全当前数据结构或表达式的这一项。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        status: 'interrupted',  // 记录当前执行或资源状态。
        activeTasks: [],  // 记录当前尚未结束的图任务。
        pendingInterrupt: {  // 记录尚待用户决定的 HITL 卡片。
          interrupt_id,  // 补全当前数据结构或表达式的这一项。
          kind,  // 补全当前数据结构或表达式的这一项。
          title,  // 补全当前数据结构或表达式的这一项。
          description,  // 补全当前数据结构或表达式的这一项。
          payload,  // 补全当前数据结构或表达式的这一项。
        },  // 结束或衔接当前声明、表达式或组件参数。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    case 'thread_title':  // 把已保存标题同步到会话列表。
    case 'state_update':  // 在检查器中同步最新图状态。
      return state;  // 以当前分支的结果结束本步骤。

    case 'error':  // 处理 error 状态对应的分支。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        status: 'error',  // 记录当前执行或资源状态。
        activeTasks: [],  // 记录当前尚未结束的图任务。
        errorMessage: sseEvent.data.message,  // 记录面向用户的错误提示。
      };  // 结束或衔接当前声明、表达式或组件参数。

    // 把耗时归入本轮用户消息，归还活跃执行标识，并按终态保留等待或错误。
    case 'done': {  // 写入执行终态和轮次耗时。
      const { duration_ms, final_message_id, run_id } = sseEvent.data;
      const userIndex = state.messages.findLastIndex((message) => message.role === 'user');  // 计算或保存 userIndex。
      const messages = duration_ms != null && userIndex >= 0  // 计算或保存按时间排列的消息。
        ? state.messages.map((message, index) => index === userIndex ? { ...message, duration_ms } : message)  // 补全当前数据结构或表达式的这一项。
        : state.messages;  // 补全当前数据结构或表达式的这一项。
      const nextStatus: ChatRunStatus =  // 计算或保存 nextStatus。
        sseEvent.data.status === 'interrupted'  // 补全当前数据结构或表达式的这一项。
          ? 'interrupted'  // 补全当前数据结构或表达式的这一项。
          : sseEvent.data.status === 'error'  // 补全当前数据结构或表达式的这一项。
            ? 'error'  // 补全当前数据结构或表达式的这一项。
            : 'idle';  // 补全当前数据结构或表达式的这一项。
      return {  // 返回这一分支计算出的对象。
        ...state,  // 展开已有属性，供当前对象或组件复用。
        messages,  // 补全当前数据结构或表达式的这一项。
        status: nextStatus,  // 记录当前执行或资源状态。
        completedReply: nextStatus === 'idle' && sseEvent.data.status === 'completed' && final_message_id
          && state.activeRunId === run_id ? { runId: run_id, messageId: final_message_id } : state.completedReply,
        activeTasks: [],  // 记录当前尚未结束的图任务。
        activeRunId: null,  // 记录用来过滤过期 SSE 的执行 ID。
      };  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
