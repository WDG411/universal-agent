import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  ConsoleUserItem,
  RevokeSessionsResponse,
  RevokeUserSessionsRequest,
  SetUserStatusRequest,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';

export const consoleQueryKeys = {
  users: ['console', 'users'] as const,
};

export function useConsoleUsers() {
  return useQuery({
    queryKey: consoleQueryKeys.users,
    queryFn: () => httpGet<ConsoleUserItem[]>('/console/users'),
  });
}

export function useSetConsoleUserStatus() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: SetUserStatusRequest) =>
      httpPost<SetUserStatusRequest, ConsoleUserItem>('/console/users/set-status', body),
    onSuccess: (updated) => {
      queryClient.setQueryData<ConsoleUserItem[]>(consoleQueryKeys.users, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.users });
    },
  });
}

export function useRevokeConsoleUserSessions() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: RevokeUserSessionsRequest) =>
      httpPost<RevokeUserSessionsRequest, RevokeSessionsResponse>('/console/users/revoke-sessions', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.users });
    },
  });
}
