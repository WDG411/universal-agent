import { useQuery } from '@tanstack/react-query';
import type {
  CreateRoleRequest,
  DeleteRoleRequest,
  OkResponse,
  PermissionItem,
  RoleItem,
  UpdateRoleRequest,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';
import {
  CONSOLE_LIST_STALE_MS,
  CONSOLE_STATIC_STALE_MS,
  consoleQueryKeys,
  useConsoleMutation,
} from './shared';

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
  return useConsoleMutation<CreateRoleRequest, RoleItem>({
    mutationFn: (body) => httpPost('/console/roles/create', body),
    invalidate: [consoleQueryKeys.roles],
  });
}

export function useUpdateRole() {
  return useConsoleMutation<UpdateRoleRequest, RoleItem>({
    mutationFn: (body) => httpPost('/console/roles/update', body),
    invalidate: [consoleQueryKeys.roles],
  });
}

export function useDeleteRole() {
  return useConsoleMutation<DeleteRoleRequest, OkResponse>({
    mutationFn: (body) => httpPost('/console/roles/delete', body),
    invalidate: [consoleQueryKeys.roles, consoleQueryKeys.users],
  });
}
