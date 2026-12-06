import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type {
  AnnouncementItem,
  ConsoleUserItem,
  CreateAnnouncementRequest,
  CreateMailAccountRequest,
  CreateRoleRequest,
  DeleteAnnouncementRequest,
  DeleteMailAccountRequest,
  DeleteRoleRequest,
  DeleteUserRequest,
  MailAccountItem,
  ManagedApiItem,
  OkResponse,
  PermissionItem,
  ResetSystemPromptRequest,
  RevokeSessionsResponse,
  RevokeUserSessionsRequest,
  RoleItem,
  SetUserStatusRequest,
  SystemPromptItem,
  TestMailAccountRequest,
  ToggleAnnouncementRequest,
  ToggleMailAccountRequest,
  ToggleManagedApiRequest,
  UpdateAnnouncementRequest,
  UpdateMailAccountRequest,
  UpdateRoleRequest,
  UpdateSystemPromptRequest,
  UpdateUserRequest,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';

const CONSOLE_USERS_STALE_MS = 30_000;
const CONSOLE_LIST_STALE_MS = 2 * 60_000;
const CONSOLE_STATIC_STALE_MS = 10 * 60_000;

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

export function useConsoleUsers() {
  return useQuery({
    queryKey: consoleQueryKeys.users,
    queryFn: () => httpGet<ConsoleUserItem[]>('/console/users'),
    staleTime: CONSOLE_USERS_STALE_MS,
  });
}

export function useUpdateConsoleUser() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: UpdateUserRequest) =>
      httpPost<UpdateUserRequest, ConsoleUserItem>('/console/users/update', body),
    onSuccess: (updated) => {
      queryClient.setQueryData<ConsoleUserItem[]>(consoleQueryKeys.users, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.users });
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.roles });
    },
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

export function useDeleteConsoleUser() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: DeleteUserRequest) =>
      httpPost<DeleteUserRequest, OkResponse>('/console/users/delete', body),
    onSuccess: (_res, variables) => {
      queryClient.setQueryData<ConsoleUserItem[]>(consoleQueryKeys.users, (prev) =>
        prev ? prev.filter((item) => item.id !== variables.user_id) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.users });
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.roles });
    },
  });
}

export function useConsoleRoles(options?: { enabled?: boolean }) {
  return useQuery({
    queryKey: consoleQueryKeys.roles,
    queryFn: () => httpGet<RoleItem[]>('/console/roles'),
    enabled: options?.enabled ?? true,
    staleTime: CONSOLE_LIST_STALE_MS,
  });
}

export function useConsolePermissions(options?: { enabled?: boolean }) {
  return useQuery({
    queryKey: consoleQueryKeys.permissions,
    queryFn: () => httpGet<PermissionItem[]>('/console/permissions'),
    enabled: options?.enabled ?? true,
    staleTime: CONSOLE_STATIC_STALE_MS,
  });
}

export function useCreateRole() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: CreateRoleRequest) =>
      httpPost<CreateRoleRequest, RoleItem>('/console/roles/create', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.roles });
    },
  });
}

export function useUpdateRole() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: UpdateRoleRequest) =>
      httpPost<UpdateRoleRequest, RoleItem>('/console/roles/update', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.roles });
    },
  });
}

export function useDeleteRole() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: DeleteRoleRequest) =>
      httpPost<DeleteRoleRequest, OkResponse>('/console/roles/delete', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.roles });
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.users });
    },
  });
}

export function useConsoleApis() {
  return useQuery({
    queryKey: consoleQueryKeys.apis,
    queryFn: () => httpGet<ManagedApiItem[]>('/console/apis'),
    staleTime: CONSOLE_LIST_STALE_MS,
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

export function useConsolePrompts() {
  return useQuery({
    queryKey: consoleQueryKeys.prompts,
    queryFn: () => httpGet<SystemPromptItem[]>('/console/prompts'),
    staleTime: CONSOLE_LIST_STALE_MS,
  });
}

export function useUpdateConsolePrompt() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: UpdateSystemPromptRequest) =>
      httpPost<UpdateSystemPromptRequest, SystemPromptItem>('/console/prompts/update', body),
    onSuccess: (updated) => {
      queryClient.setQueryData<SystemPromptItem[]>(consoleQueryKeys.prompts, (prev) =>
        prev ? prev.map((item) => (item.key === updated.key ? updated : item)) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.prompts });
    },
  });
}

export function useResetConsolePrompt() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: ResetSystemPromptRequest) =>
      httpPost<ResetSystemPromptRequest, SystemPromptItem>('/console/prompts/reset', body),
    onSuccess: (updated) => {
      queryClient.setQueryData<SystemPromptItem[]>(consoleQueryKeys.prompts, (prev) =>
        prev ? prev.map((item) => (item.key === updated.key ? updated : item)) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.prompts });
    },
  });
}

export function useConsoleAnnouncements() {
  return useQuery({
    queryKey: consoleQueryKeys.announcements,
    queryFn: () => httpGet<AnnouncementItem[]>('/console/announcements'),
    staleTime: CONSOLE_LIST_STALE_MS,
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

export function useConsoleMailAccounts() {
  return useQuery({
    queryKey: consoleQueryKeys.mailAccounts,
    queryFn: () => httpGet<MailAccountItem[]>('/console/mail-accounts'),
    staleTime: CONSOLE_LIST_STALE_MS,
  });
}

export function useCreateMailAccount() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: CreateMailAccountRequest) =>
      httpPost<CreateMailAccountRequest, MailAccountItem>('/console/mail-accounts/create', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.mailAccounts });
    },
  });
}

export function useUpdateMailAccount() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: UpdateMailAccountRequest) =>
      httpPost<UpdateMailAccountRequest, MailAccountItem>('/console/mail-accounts/update', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.mailAccounts });
    },
  });
}

export function useToggleMailAccount() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: ToggleMailAccountRequest) =>
      httpPost<ToggleMailAccountRequest, MailAccountItem>('/console/mail-accounts/toggle', body),
    onSuccess: (updated) => {
      queryClient.setQueryData<MailAccountItem[]>(consoleQueryKeys.mailAccounts, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.mailAccounts });
    },
  });
}

export function useDeleteMailAccount() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: DeleteMailAccountRequest) =>
      httpPost<DeleteMailAccountRequest, OkResponse>('/console/mail-accounts/delete', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.mailAccounts });
    },
  });
}

export function useTestMailAccount() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: TestMailAccountRequest) =>
      httpPost<TestMailAccountRequest, MailAccountItem>('/console/mail-accounts/test', body),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: consoleQueryKeys.mailAccounts });
    },
  });
}
