import { useQuery } from '@tanstack/react-query';
import type {
  CreateMailAccountRequest,
  DeleteMailAccountRequest,
  MailAccountItem,
  OkResponse,
  TestMailAccountRequest,
  ToggleMailAccountRequest,
  UpdateMailAccountRequest,
} from '@/protocol/api';
import { httpPost } from '@/shared/api/http';
import {
  CONSOLE_LIST_STALE_MS,
  consoleQueryKeys,
  getSecretList,
  postSecretItem,
  useConsoleMutation,
} from './shared';

export function useConsoleMailAccounts() {
  return useQuery({
    queryKey: consoleQueryKeys.mailAccounts,
    queryFn: ({ signal }) => getSecretList<MailAccountItem>('/console/mail-accounts', signal),
    staleTime: CONSOLE_LIST_STALE_MS,
  });
}

export function useCreateMailAccount() {
  return useConsoleMutation<CreateMailAccountRequest, MailAccountItem>({
    mutationFn: (body) => postSecretItem('/console/mail-accounts/create', body),
    invalidate: [consoleQueryKeys.mailAccounts],
  });
}

export function useUpdateMailAccount() {
  return useConsoleMutation<UpdateMailAccountRequest, MailAccountItem>({
    mutationFn: (body) => postSecretItem('/console/mail-accounts/update', body),
    invalidate: [consoleQueryKeys.mailAccounts],
  });
}

export function useToggleMailAccount() {
  return useConsoleMutation<ToggleMailAccountRequest, MailAccountItem>({
    mutationFn: (body) => postSecretItem('/console/mail-accounts/toggle', body),
    invalidate: [consoleQueryKeys.mailAccounts],
    onSuccess: (updated, _vars, queryClient) => {
      queryClient.setQueryData<MailAccountItem[]>(consoleQueryKeys.mailAccounts, (prev) =>
        prev ? prev.map((item) => (item.id === updated.id ? updated : item)) : prev,
      );
    },
  });
}

export function useDeleteMailAccount() {
  return useConsoleMutation<DeleteMailAccountRequest, OkResponse>({
    mutationFn: (body) => httpPost('/console/mail-accounts/delete', body),
    invalidate: [consoleQueryKeys.mailAccounts],
  });
}

export function useTestMailAccount() {
  return useConsoleMutation<TestMailAccountRequest, MailAccountItem>({
    mutationFn: (body) => postSecretItem('/console/mail-accounts/test', body),
    invalidate: [consoleQueryKeys.mailAccounts],
  });
}
