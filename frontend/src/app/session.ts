// 统一清理或切换工作台会话，确保停止旧 SSE、取消在途查询并清空缓存后再加载新身份。

import type { QueryClient } from '@tanstack/react-query';
import { useAuthStore } from '@/features/auth/store';
import { useKnowledgeStore } from '@/features/conversations/runtime/attachments';
import { useChatStore } from '@/features/conversations/runtime/store';
import { resetDiagnostics } from '@/features/diagnostics/controller';
import { resetTransportKeyPair } from '@/shared/lib/secretTransport';

function resetClientStores(queryClient: QueryClient): void {
  useChatStore.getState().resetAll();
  useKnowledgeStore.getState().resetAll();
  resetDiagnostics();
  resetTransportKeyPair();
  void queryClient.cancelQueries();
  queryClient.clear();
}

export function clearWorkspaceSession(queryClient: QueryClient): void {
  resetClientStores(queryClient);
  useAuthStore.getState().logout();
}

export async function switchWorkspaceSession(
  queryClient: QueryClient,
  nextToken: string | null,
): Promise<void> {
  resetClientStores(queryClient);
  if (!nextToken) {
    useAuthStore.getState().clearLocalSession();
    return;
  }
  useAuthStore.setState({ token: nextToken, user: null, initialized: false });
  await useAuthStore.getState().bootstrap();
}
