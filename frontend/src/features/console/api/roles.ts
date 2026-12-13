import { useQuery } from '@tanstack/react-query';
import type {
  CreateRoleRequest,
  DeleteRoleRequest,
  OkResponse,
  PermissionItem,
  RoleItem,
  UpdateRoleRequest,
} from '@/protocol/api';
import { PERMISSIONS } from '@/features/auth/permissions';
import { ApiError, httpGet, httpPost } from '@/shared/api/http';
import {
  CONSOLE_LIST_STALE_MS,
  CONSOLE_STATIC_STALE_MS,
  consoleQueryKeys,
  useConsoleMutation,
} from './shared';

type RawRoleItem = Partial<RoleItem> & {
  role?: string;
  display_name?: string;
  member_count?: number;
};

function normalizeRole(raw: RawRoleItem): RoleItem {
  const code = raw.code ?? raw.role ?? 'user';
  return {
    code,
    name: raw.name ?? raw.display_name ?? code,
    description: raw.description ?? '',
    is_system: raw.is_system ?? (code === 'admin' || code === 'user' || code === 'member'),
    permissions: Array.isArray(raw.permissions) ? raw.permissions : [],
    user_count: raw.user_count ?? raw.member_count ?? 0,
    created_at: raw.created_at ?? new Date().toISOString(),
  };
}

export function useConsoleRoles(options?: { enabled?: boolean }) {
  return useQuery({
    queryKey: consoleQueryKeys.roles,
    queryFn: async () => {
      const list = await httpGet<RawRoleItem[]>('/admin/roles');
      return list.map(normalizeRole);
    },
    enabled: options?.enabled ?? true,
    staleTime: CONSOLE_LIST_STALE_MS,
  });
}

export function useConsolePermissions(options?: { enabled?: boolean }) {
  return useQuery({
    queryKey: consoleQueryKeys.permissions,
    queryFn: async () => {
      try {
        return await httpGet<PermissionItem[]>('/console/permissions');
      } catch (error) {
        if (error instanceof ApiError && error.status === 404) {
          return Object.values(PERMISSIONS).map((code) => ({
            code,
            group: code.split(':')[0] ?? 'system',
            description: code,
          }));
        }
        throw error;
      }
    },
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
