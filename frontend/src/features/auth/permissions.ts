import type { UserInfo } from '@/protocol/api';

export const PERMISSIONS = {
  CONSOLE_ACCESS: 'console:access',
  SYSTEM_SETTINGS_WRITE: 'system:settings:write',
} as const;

export function hasPermission(user: UserInfo | null | undefined, permission: string): boolean {
  return Boolean(user?.permissions?.includes(permission));
}

export function hasRole(user: UserInfo | null | undefined, role: string): boolean {
  return Boolean(user?.roles?.includes(role));
}
