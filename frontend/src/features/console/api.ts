import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  AnnouncementItem,
  ConsoleUserItem,
  CreateAnnouncementRequest,
  DeleteAnnouncementRequest,
  ManagedApiItem,
  OkResponse,
  RevokeSessionsResponse,
  RevokeUserSessionsRequest,
  SetUserStatusRequest,
  ToggleAnnouncementRequest,
  ToggleManagedApiRequest,
  UpdateAnnouncementRequest,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';

export const consoleQueryKeys = {
  users: ['console', 'users'] as const,
  apis: ['console', 'apis'] as const,
  announcements: ['console', 'announcements'] as const,
  activeAnnouncements: ['announcements', 'active'] as const,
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

export function useConsoleAnnouncements() {
  return useQuery({
    queryKey: consoleQueryKeys.announcements,
    queryFn: () => httpGet<AnnouncementItem[]>('/console/announcements'),
  });
}

export function useActiveAnnouncements() {
  return useQuery({
    queryKey: consoleQueryKeys.activeAnnouncements,
    queryFn: () => httpGet<AnnouncementItem[]>('/announcements/active'),
    staleTime: 60_000,
  });
}

export function useCreateAnnouncement() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: CreateAnnouncementRequest) =>
      httpPost<CreateAnnouncementRequest, AnnouncementItem>('/console/announcements/create', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.announcements });
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.activeAnnouncements });
    },
  });
}

export function useUpdateAnnouncement() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: UpdateAnnouncementRequest) =>
      httpPost<UpdateAnnouncementRequest, AnnouncementItem>('/console/announcements/update', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.announcements });
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.activeAnnouncements });
    },
  });
}

export function useToggleAnnouncement() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: ToggleAnnouncementRequest) =>
      httpPost<ToggleAnnouncementRequest, AnnouncementItem>('/console/announcements/toggle', body),
    onSuccess: (updated) => {
      queryClient.setQueryData<AnnouncementItem[]>(consoleQueryKeys.announcements, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.announcements });
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.activeAnnouncements });
    },
  });
}

export function useDeleteAnnouncement() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: DeleteAnnouncementRequest) =>
      httpPost<DeleteAnnouncementRequest, OkResponse>('/console/announcements/delete', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.announcements });
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.activeAnnouncements });
    },
  });
}
