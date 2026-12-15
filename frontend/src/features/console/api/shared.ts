// 控制台共享查询键、密文透传原语与声明式变更 Hook（消除各子域重复的 invalidate/optimistic 模板代码）。
// 密文字段保留在 React Query 缓存中，仅在对应编辑弹窗打开时按需在本地解密。

import { useMutation, useQueryClient, type QueryKey } from '@tanstack/react-query';
import { httpGet, httpPost } from '@/shared/api/http';
import { getClientPubkeyHeaders } from '@/shared/lib/secretTransport';

export const CONSOLE_USERS_STALE_MS = 30_000;
export const CONSOLE_LIST_STALE_MS = 2 * 60_000;
export const CONSOLE_STATIC_STALE_MS = 10 * 60_000;

export const consoleQueryKeys = {
  users: ['console', 'users'] as const,
  roles: ['console', 'roles'] as const,
  permissions: ['console', 'permissions'] as const,
  apis: ['console', 'apis'] as const,
  prompts: ['console', 'prompts'] as const,
  announcements: ['console', 'announcements'] as const,
  activeAnnouncements: ['announcements', 'active'] as const,
  mailAccounts: ['console', 'mail-accounts'] as const,
  ttsEngines: ['console', 'tts-engines'] as const,
};

export async function getSecretList<T extends { password?: string | null }>(
  path: string,
  signal?: AbortSignal,
): Promise<T[]> {
  const headers = await getClientPubkeyHeaders();
  return httpGet<T[]>(path, undefined, signal, headers);
}

export async function postSecretItem<TReq, TRes extends { password?: string | null }>(
  path: string,
  body: TReq,
): Promise<TRes> {
  const headers = await getClientPubkeyHeaders();
  return httpPost<TReq, TRes>(path, body, undefined, headers);
}

interface ConsoleMutationOptions<TReq, TRes> {
  mutationFn: (body: TReq) => Promise<TRes>;
  invalidate: readonly QueryKey[];
  onSuccess?: (data: TRes, variables: TReq, queryClient: ReturnType<typeof useQueryClient>) => void;
}

export function useConsoleMutation<TReq, TRes>({
  mutationFn,
  invalidate,
  onSuccess,
}: ConsoleMutationOptions<TReq, TRes>) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn,
    onSuccess: (data, variables) => {
      onSuccess?.(data, variables, queryClient);
      for (const queryKey of invalidate) {
        void queryClient.invalidateQueries({ queryKey });
      }
    },
  });
}
