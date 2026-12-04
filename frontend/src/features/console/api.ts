import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  ConsoleUserItem,
  ManagedApiItem,
  ToggleManagedApiRequest,
  RevokeSessionsResponse,
  RevokeUserSessionsRequest,
  SetUserStatusRequest,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';

export const consoleQueryKeys = {
  users: ['console', 'users'] as const,
  apis: ['console', 'apis'] as const,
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

export function useConsoleApis() {
  return useQuery({
    queryKey: consoleQueryKeys.apis,
    queryFn: () => httpGet<ManagedApiItem[]>('/console/apis'),
  });
}

export function useToggleConsoleApi() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: ToggleManagedApiRequest) =>
      httpPost<ToggleManagedApiRequest, ManagedApiItem>('/console/apis/toggle', body),
    onSuccess: (updated) => {
      queryClient.setQueryData<ManagedApiItem[]>(consoleQueryKeys.apis, (prev) =>
        prev ? prev.map((item) => (item.key === updated.key ? updated : item)) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.apis });
    },
  });
}
