import type { UserInfo } from '@/protocol/api';

export const PERMISSIONS = {
  CONSOLE_ACCESS: 'console:access',
  CONSOLE_ANALYTICS_READ: 'console:analytics:read',
  CONSOLE_USERS_READ: 'console:users:read',
  CONSOLE_USERS_WRITE: 'console:users:write',
  CONSOLE_USERS_ASSIGN_ROLES: 'console:users:assign_roles',
  CONSOLE_ROLES_READ: 'console:roles:read',
  CONSOLE_ROLES_WRITE: 'console:roles:write',
  CONSOLE_APIS_READ: 'console:apis:read',
  CONSOLE_APIS_WRITE: 'console:apis:write',
  CONSOLE_ANNOUNCEMENTS_READ: 'console:announcements:read',
  CONSOLE_ANNOUNCEMENTS_WRITE: 'console:announcements:write',
  CONSOLE_MAIL_READ: 'console:mail:read',
  CONSOLE_MAIL_WRITE: 'console:mail:write',
  SYSTEM_SETTINGS_WRITE: 'system:settings:write',
} as const;

export function hasPermission(user: UserInfo | null | undefined, permission: string): boolean {
  return Boolean(user?.permissions?.includes(permission));
}

export function hasRole(user: UserInfo | null | undefined, role: string): boolean {
  return Boolean(user?.roles?.includes(role));
}
