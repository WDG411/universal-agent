import { useQuery } from '@tanstack/react-query';
import type {
  ConsoleUserItem,
  DeleteUserRequest,
  OkResponse,
  RevokeSessionsResponse,
  RevokeUserSessionsRequest,
  SetUserStatusRequest,
  UpdateUserRequest,
} from '@/protocol/api';
import { httpPost } from '@/shared/api/http';
import {
  CONSOLE_USERS_STALE_MS,
  consoleQueryKeys,
  getSecretList,
  postSecretItem,
  useConsoleMutation,
} from './shared';

type RawConsoleUser = Partial<ConsoleUserItem> & {
  id?: number | string;
  is_active?: boolean;
  password_encrypted?: string | null;
};

function normalizeConsoleUser(raw: RawConsoleUser): ConsoleUserItem {
  const roleStr = raw.role === 'member' ? 'user' : (raw.role ?? 'user');
  const roles = Array.isArray(raw.roles) && raw.roles.length > 0 ? raw.roles : [roleStr];
  const parsedId = typeof raw.id === 'number' ? raw.id : Number.parseInt(String(raw.id ?? '0'), 10) || 0;
  return {
    id: parsedId,
    username: raw.username ?? '',
    email: raw.email ?? '',
    password: raw.password ?? raw.password_encrypted ?? null,
    status: raw.status ?? (raw.is_active === false ? 'disabled' : 'active'),
    role: roles[0],
    roles,
    active_sessions: raw.active_sessions ?? 0,
    created_at: raw.created_at ?? new Date().toISOString(),
  };
}

export function useConsoleUsers() {
  return useQuery({
    queryKey: consoleQueryKeys.users,
    queryFn: async ({ signal }) => {
      const list = await getSecretList<RawConsoleUser>('/admin/users', signal);
      return list.map(normalizeConsoleUser);
    },
    staleTime: CONSOLE_USERS_STALE_MS,
  });
}

export function useUpdateConsoleUser() {
  return useConsoleMutation<UpdateUserRequest, ConsoleUserItem>({
    mutationFn: (body) => postSecretItem('/console/users/update', body),
    invalidate: [consoleQueryKeys.users, consoleQueryKeys.roles],
    onSuccess: (updated, _vars, queryClient) => {
      queryClient.setQueryData<ConsoleUserItem[]>(consoleQueryKeys.users, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
    },
  });
}

export function useSetConsoleUserStatus() {
  return useConsoleMutation<SetUserStatusRequest, ConsoleUserItem>({
    mutationFn: (body) => postSecretItem('/console/users/set-status', body),
    invalidate: [consoleQueryKeys.users],
    onSuccess: (updated, _vars, queryClient) => {
      queryClient.setQueryData<ConsoleUserItem[]>(consoleQueryKeys.users, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
    },
  });
}

export function useRevokeConsoleUserSessions() {
  return useConsoleMutation<RevokeUserSessionsRequest, RevokeSessionsResponse>({
    mutationFn: (body) => httpPost('/console/users/revoke-sessions', body),
    invalidate: [consoleQueryKeys.users],
  });
}

export function useDeleteConsoleUser() {
  return useConsoleMutation<DeleteUserRequest, OkResponse>({
    mutationFn: (body) => httpPost('/console/users/delete', body),
    invalidate: [consoleQueryKeys.users, consoleQueryKeys.roles],
    onSuccess: (_res, variables, queryClient) => {
      queryClient.setQueryData<ConsoleUserItem[]>(consoleQueryKeys.users, (prev) =>
        prev ? prev.filter((item) => item.id !== variables.user_id) : prev,
      );
    },
  });
}
