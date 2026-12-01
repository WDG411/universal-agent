// 同时清理对话流、挂载、诊断和服务端查询缓存，避免账号切换时混入上一个账号的数据。

import type { QueryClient } from '@tanstack/react-query';  // 管理服务端数据缓存、查询和变更。
import { useAuthStore } from '@/features/auth/store';  // 引入 @/features/auth/store 提供的能力。
import { useKnowledgeStore } from '@/features/conversations/runtime/attachments';  // 引入 @/features/conversations/runtime/attachments 提供的能力。
import { useChatStore } from '@/features/conversations/runtime/store';  // 引入 @/features/conversations/runtime/store 提供的能力。
import { resetDiagnostics } from '@/features/diagnostics/controller';  // 引入 @/features/diagnostics/controller 提供的能力。

export function clearWorkspaceSession(queryClient: QueryClient) {  // 声明 clearWorkspaceSession 的调用入口及其输入约定。
  useChatStore.getState().resetAll();  // 执行 useChatStore.getState，更新或消费当前数据。
  useKnowledgeStore.getState().resetAll();  // 执行 useKnowledgeStore.getState，更新或消费当前数据。
  resetDiagnostics();  // 执行 resetDiagnostics，更新或消费当前数据。
  queryClient.clear();  // 执行 queryClient.clear，更新或消费当前数据。
  useAuthStore.getState().logout();  // 执行 useAuthStore.getState，更新或消费当前数据。
}  // 结束或衔接当前声明、表达式或组件参数。
