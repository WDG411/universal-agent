// 控制台共享查询键、密文解包原语与声明式变更 Hook（消除各子域重复的 invalidate/optimistic 模板代码）。

import { useMutation, useQueryClient, type QueryKey } from '@tanstack/react-query';
import { httpGet, httpPost } from '@/shared/api/http';
import { decryptTransportSecret, getClientPubkeyHeaders } from '@/shared/lib/secretTransport';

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
};

export async function decryptPasswordField<T extends { password?: string | null }>(item: T): Promise<T> {
  if (item.password === undefined || item.password === null) return item;
  return {
    ...item,
    password: await decryptTransportSecret(item.password),
  };
}

export async function getSecretList<T extends { password?: string | null }>(
  path: string,
  signal?: AbortSignal,
): Promise<T[]> {
  const headers = await getClientPubkeyHeaders();
  const list = await httpGet<T[]>(path, undefined, signal, headers);
  return Promise.all(list.map(decryptPasswordField));
}

export async function postSecretItem<TReq, TRes extends { password?: string | null }>(
  path: string,
  body: TReq,
): Promise<TRes> {
  const headers = await getClientPubkeyHeaders();
  const item = await httpPost<TReq, TRes>(path, body, undefined, headers);
  return decryptPasswordField(item);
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
