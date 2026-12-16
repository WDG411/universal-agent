import { useQuery } from '@tanstack/react-query';
import type {
  AnnouncementItem,
  CreateAnnouncementRequest,
  DeleteAnnouncementRequest,
  ManagedApiItem,
  OkResponse,
  ResetSystemPromptRequest,
  SystemPromptItem,
  ToggleAnnouncementRequest,
  ToggleManagedApiRequest,
  UpdateAnnouncementRequest,
  UpdateSystemPromptRequest,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';
import { CONSOLE_LIST_STALE_MS, consoleQueryKeys, useConsoleMutation } from './shared';

export function useConsoleApis() {
  return useQuery({
    queryKey: consoleQueryKeys.apis,
    queryFn: () => httpGet<ManagedApiItem[]>('/console/apis'),
    staleTime: CONSOLE_LIST_STALE_MS,
  });
}

export function useToggleConsoleApi() {
  return useConsoleMutation<ToggleManagedApiRequest, ManagedApiItem>({
    mutationFn: (body) => httpPost('/console/apis/toggle', body),
    invalidate: [consoleQueryKeys.apis, ['knowledge', 'status'], ['knowledge', 'list']],
    onSuccess: (updated, _vars, queryClient) => {
      queryClient.setQueryData<ManagedApiItem[]>(consoleQueryKeys.apis, (prev) =>
        prev ? prev.map((item) => (item.key === updated.key ? updated : item)) : prev,
      );
      if (updated.key === 'knowledge_entry') {
        queryClient.setQueryData(['knowledge', 'status'], { enabled: updated.enabled });
        if (!updated.enabled) {
          queryClient.setQueryData(['knowledge', 'list'], []);
        }
      }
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
  return useConsoleMutation<UpdateSystemPromptRequest, SystemPromptItem>({
    mutationFn: (body) => httpPost('/console/prompts/update', body),
    invalidate: [consoleQueryKeys.prompts],
    onSuccess: (updated, _vars, queryClient) => {
      queryClient.setQueryData<SystemPromptItem[]>(consoleQueryKeys.prompts, (prev) =>
        prev ? prev.map((item) => (item.key === updated.key ? updated : item)) : prev,
      );
    },
  });
}

export function useResetConsolePrompt() {
  return useConsoleMutation<ResetSystemPromptRequest, SystemPromptItem>({
    mutationFn: (body) => httpPost('/console/prompts/reset', body),
    invalidate: [consoleQueryKeys.prompts],
    onSuccess: (updated, _vars, queryClient) => {
      queryClient.setQueryData<SystemPromptItem[]>(consoleQueryKeys.prompts, (prev) =>
        prev ? prev.map((item) => (item.key === updated.key ? updated : item)) : prev,
      );
    },
  });
}

export function useConsoleAnnouncements() {
  return useQuery({
    queryKey: consoleQueryKeys.announcements,
    queryFn: () => httpGet<AnnouncementItem[]>('/admin/announcements'),
    staleTime: CONSOLE_LIST_STALE_MS,
  });
}

export function useActiveAnnouncements() {
  return useQuery({
    queryKey: consoleQueryKeys.activeAnnouncements,
    queryFn: () => httpGet<AnnouncementItem[]>('/announcements'),
    staleTime: 60_000,
  });
}

export function useCreateAnnouncement() {
  return useConsoleMutation<CreateAnnouncementRequest, AnnouncementItem>({
    mutationFn: (body) => httpPost('/admin/announcements', body),
    invalidate: [consoleQueryKeys.announcements, consoleQueryKeys.activeAnnouncements],
  });
}

export function useUpdateAnnouncement() {
  return useConsoleMutation<UpdateAnnouncementRequest, AnnouncementItem>({
    mutationFn: (body) => httpPost('/console/announcements/update', body),
    invalidate: [consoleQueryKeys.announcements, consoleQueryKeys.activeAnnouncements],
  });
}

export function useToggleAnnouncement() {
  return useConsoleMutation<ToggleAnnouncementRequest, AnnouncementItem>({
    mutationFn: (body) => httpPost('/console/announcements/toggle', body),
    invalidate: [consoleQueryKeys.announcements, consoleQueryKeys.activeAnnouncements],
    onSuccess: (updated, _vars, queryClient) => {
      queryClient.setQueryData<AnnouncementItem[]>(consoleQueryKeys.announcements, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
    },
  });
}

export function useDeleteAnnouncement() {
  return useConsoleMutation<DeleteAnnouncementRequest, OkResponse>({
    mutationFn: (body) => httpPost('/console/announcements/delete', body),
    invalidate: [consoleQueryKeys.announcements, consoleQueryKeys.activeAnnouncements],
  });
}
