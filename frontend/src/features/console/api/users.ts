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

export function useConsoleUsers() {
  return useQuery({
    queryKey: consoleQueryKeys.users,
    queryFn: ({ signal }) => getSecretList<ConsoleUserItem>('/console/users', signal),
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
