// 同时清理对话流、挂载、诊断和服务端查询缓存，避免账号切换时混入上一个账号的数据。

import type { QueryClient } from '@tanstack/react-query';
import { useAuthStore } from '@/features/auth/store';
import { useKnowledgeStore } from '@/features/conversations/runtime/attachments';
import { useChatStore } from '@/features/conversations/runtime/store';
import { resetDiagnostics } from '@/features/diagnostics/controller';

export function clearWorkspaceSession(queryClient: QueryClient) {
  useChatStore.getState().resetAll();
  useKnowledgeStore.getState().resetAll();
  resetDiagnostics();
  queryClient.clear();
  useAuthStore.getState().logout();
}
