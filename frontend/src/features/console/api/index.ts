// 控制台 API 统一聚合入口，保持对外部调用方的零破坏兼容。

export { consoleQueryKeys } from './shared';
export {
  useConsoleUsers,
  useDeleteConsoleUser,
  useRevokeConsoleUserSessions,
  useSetConsoleUserStatus,
  useUpdateConsoleUser,
} from './users';
export {
  useConsolePermissions,
  useConsoleRoles,
  useCreateRole,
  useDeleteRole,
  useUpdateRole,
} from './roles';
export {
  useActiveAnnouncements,
  useConsoleAnnouncements,
  useConsoleApis,
  useConsolePrompts,
  useCreateAnnouncement,
  useDeleteAnnouncement,
  useResetConsolePrompt,
  useToggleAnnouncement,
  useToggleConsoleApi,
  useUpdateAnnouncement,
  useUpdateConsolePrompt,
} from './content';
export {
  useConsoleMailAccounts,
  useCreateMailAccount,
  useDeleteMailAccount,
  useTestMailAccount,
  useToggleMailAccount,
  useUpdateMailAccount,
} from './mail';
export { useConsoleTtsEngines, usePowerTtsEngine, useSwitchTtsEngine } from './tts';
