import { useMemo, useState } from 'react';
import { Inbox, LogOut, Search, ShieldCheck, UserCheck, UserX } from 'lucide-react';
import { toast } from 'sonner';
import { useAuthStore } from '@/features/auth/store';
import type { ConsoleUserItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Select } from '@/shared/components/ui/Select';
import { cn } from '@/shared/lib/cn';
import {
  useConsoleUsers,
  useRevokeConsoleUserSessions,
  useSetConsoleUserStatus,
} from './api';

type PendingAction =
  | { kind: 'status'; user: ConsoleUserItem; nextStatus: 'active' | 'disabled' }
  | { kind: 'revoke'; user: ConsoleUserItem };

const STATUS_FILTER_OPTIONS = [
  { value: 'all', label: '全部状态' },
  { value: 'active', label: '正常' },
  { value: 'disabled', label: '已禁用' },
];

const ROLE_LABELS: Record<string, string> = {
  admin: '管理员',
  user: '普通用户',
};

function formatDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function UserManagement() {
  const currentUser = useAuthStore((s) => s.user);
  const usersQuery = useConsoleUsers();
  const setStatusMutation = useSetConsoleUserStatus();
  const revokeMutation = useRevokeConsoleUserSessions();

  const [query, setQuery] = useState('');
  const [statusFilter, setStatusFilter] = useState('all');
  const [pendingAction, setPendingAction] = useState<PendingAction | null>(null);

  const filteredUsers = useMemo(() => {
    const list = usersQuery.data ?? [];
    const needle = query.trim().toLocaleLowerCase();
    return list.filter((item) => {
      if (statusFilter !== 'all' && item.status !== statusFilter) return false;
      if (needle && !item.username.toLocaleLowerCase().includes(needle)) return false;
      return true;
    });
  }, [query, statusFilter, usersQuery.data]);

  const actionBusy = setStatusMutation.isPending || revokeMutation.isPending;

  function confirmAction() {
    if (!pendingAction) return;
    if (pendingAction.kind === 'status') {
      const { user, nextStatus } = pendingAction;
      setStatusMutation.mutate(
        { user_id: user.id, status: nextStatus },
        {
          onSuccess: () => {
            setPendingAction(null);
            toast.success(nextStatus === 'disabled' ? `已禁用账号 ${user.username}` : `已启用账号 ${user.username}`);
          },
          onError: (err) => {
            toast.error(err instanceof ApiError ? err.message : '更新账号状态失败');
          },
        },
      );
      return;
    }

    const { user } = pendingAction;
    revokeMutation.mutate(
      { user_id: user.id },
      {
        onSuccess: ({ revoked_sessions }) => {
          setPendingAction(null);
          toast.success(
            revoked_sessions > 0
              ? `已强制下线 ${user.username}（撤销 ${revoked_sessions} 个会话）`
              : `${user.username} 当前无活跃会话`,
          );
        },
        onError: (err) => {
          toast.error(err instanceof ApiError ? err.message : '强制下线失败');
        },
      },
    );
  }

  if (usersQuery.isPending) {
    return (
      <div role="status" className="rounded-xl border border-[#E2E8F0] bg-white px-5 py-10 text-center text-sm text-[#64748B]">
        正在加载用户列表…
      </div>
    );
  }

  if (usersQuery.isError) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{usersQuery.error instanceof ApiError ? usersQuery.error.message : '加载用户列表失败'}</span>
        <Button size="sm" variant="outline" onClick={() => void usersQuery.refetch()}>重试</Button>
      </div>
    );
  }

  return (
    <>
      <div className="flex min-h-[480px] min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgba(15,23,42,0.03)]">
        {/* 固定顶部搜索与筛选栏 */}
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[#E2E8F0] bg-white px-4 py-3">
          <label className="relative flex min-w-44 max-w-72 flex-1 items-center">
            <Search aria-hidden="true" className="pointer-events-none absolute left-3 size-3.5 text-[#64748B]" />
            <input
              type="search"
              aria-label="搜索用户名"
              placeholder="搜索用户名"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              className="h-9 w-full rounded-full border border-[#E2E8F0] bg-[#F8FAFC] pr-3 pl-8.5 text-xs text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
            />
          </label>
          <div className="w-32">
            <Select
              ariaLabel="按状态筛选"
              value={statusFilter}
              options={STATUS_FILTER_OPTIONS}
              onValueChange={setStatusFilter}
            />
          </div>
        </div>

        {/* 粘性表头 + 居中数据区 */}
        <div className="relative min-h-[320px] flex-1 overflow-auto">
          <table className="w-full min-w-[680px] border-collapse text-center">
            <colgroup>
              <col className="w-[20%]" />
              <col className="w-[16%]" />
              <col className="w-[12%]" />
              <col className="w-[12%]" />
              <col className="w-[18%]" />
              <col className="w-[22%]" />
            </colgroup>
            <thead className="sticky top-0 z-10 bg-[#F8FAFC] shadow-[inset_0_-1px_0_#E2E8F0]">
              <tr>
                {['用户名', '角色', '状态', '活跃会话', '注册时间', '操作'].map((title) => (
                  <th
                    key={title}
                    scope="col"
                    className="relative h-11 px-4 text-center text-xs font-semibold whitespace-nowrap text-[#475569] select-none not-last:after:absolute not-last:after:top-1/2 not-last:after:right-0 not-last:after:h-3.5 not-last:after:w-px not-last:after:-translate-y-1/2 not-last:after:bg-[#CBD5E1] not-last:after:content-['']"
                  >
                    {title}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {filteredUsers.length > 0 ? (
                filteredUsers.map((item) => {
                  const isSelf = currentUser?.id === item.id;
                  const isAdmin = item.roles.includes('admin');
                  return (
                    <tr key={item.id} className="border-b border-[#F1F5F9] bg-white transition-colors hover:bg-[#F8FAFC]">
                      <td className="px-4 py-3 text-center align-middle">
                        <span className="inline-flex items-center justify-center gap-1.5 text-[13px] font-medium text-[#0F172A]">
                          <span>{item.username}</span>
                          {isSelf && (
                            <span className="rounded-full bg-[#DBEAFE] px-1.5 py-0.5 text-[10px] font-medium text-[#1D4ED8]">
                              当前
                            </span>
                          )}
                        </span>
                      </td>
                      <td className="px-4 py-3 text-center align-middle">
                        <div className="inline-flex flex-wrap items-center justify-center gap-1">
                          {item.roles.map((role) => (
                            <span
                              key={role}
                              className={cn(
                                'inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium',
                                role === 'admin'
                                  ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                                  : 'bg-[#F1F5F9] text-[#475569]',
                              )}
                            >
                              {role === 'admin' && <ShieldCheck aria-hidden="true" className="size-3" />}
                              {ROLE_LABELS[role] ?? role}
                            </span>
                          ))}
                        </div>
                      </td>
                      <td className="px-4 py-3 text-center align-middle">
                        <span
                          className={cn(
                            'inline-flex items-center justify-center gap-1.5 text-xs font-medium whitespace-nowrap',
                            item.status === 'active' ? 'text-[#0F766E]' : 'text-[#DC2626]',
                          )}
                        >
                          <span
                            aria-hidden="true"
                            className={cn(
                              'size-1.5 shrink-0 rounded-full',
                              item.status === 'active' ? 'bg-[#059669]' : 'bg-[#DC2626]',
                            )}
                          />
                          {item.status === 'active' ? '正常' : '已禁用'}
                        </span>
                      </td>
                      <td className="px-4 py-3 text-center align-middle font-mono text-xs text-[#475569]">
                        {item.active_sessions}
                      </td>
                      <td className="px-4 py-3 text-center align-middle text-xs text-[#64748B]">
                        {formatDate(item.created_at)}
                      </td>
                      <td className="px-4 py-3 text-center align-middle">
                        <div className="flex items-center justify-center gap-1.5">
                          <Button
                            variant="outline"
                            size="sm"
                            disabled={isSelf && item.status === 'active'}
                            title={isSelf && item.status === 'active' ? '不能禁用当前登录账号' : undefined}
                            onClick={() =>
                              setPendingAction({
                                kind: 'status',
                                user: item,
                                nextStatus: item.status === 'active' ? 'disabled' : 'active',
                              })
                            }
                          >
                            {item.status === 'active' ? (
                              <>
                                <UserX aria-hidden="true" className="size-3.5" />
                                禁用
                              </>
                            ) : (
                              <>
                                <UserCheck aria-hidden="true" className="size-3.5" />
                                启用
                              </>
                            )}
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            disabled={item.active_sessions === 0 || (isSelf && isAdmin)}
                            title={isSelf ? '请使用左下角菜单退出当前账号' : '强制下线所有设备'}
                            onClick={() => setPendingAction({ kind: 'revoke', user: item })}
                          >
                            <LogOut aria-hidden="true" className="size-3.5" />
                            下线
                          </Button>
                        </div>
                      </td>
                    </tr>
                  );
                })
              ) : (
                <tr>
                  <td colSpan={6} className="py-24 text-center align-middle">
                    <div className="flex flex-col items-center justify-center gap-2 text-[#94A3B8]">
                      <Inbox aria-hidden="true" className="size-8 stroke-[1.5]" />
                      <span className="text-xs font-medium">没有匹配的用户</span>
                    </div>
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>

        {/* 固定底栏 */}
        <div className="flex shrink-0 items-center justify-between border-t border-[#E2E8F0] bg-white px-4 py-2.5 text-xs text-[#64748B]">
          <span>共 {filteredUsers.length} 条</span>
        </div>
      </div>

      <DialogRoot
        open={pendingAction !== null}
        onOpenChange={(open) => {
          if (!open && !actionBusy) setPendingAction(null);
        }}
      >
        {pendingAction?.kind === 'status' && (
          <DialogContent
            title={pendingAction.nextStatus === 'disabled' ? '禁用账号' : '启用账号'}
            description={
              pendingAction.nextStatus === 'disabled'
                ? `确认禁用「${pendingAction.user.username}」？禁用后将立即撤销其所有在线会话并禁止登录。`
                : `确认重新启用「${pendingAction.user.username}」？`
            }
          >
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={actionBusy} onClick={() => setPendingAction(null)}>
                取消
              </Button>
              <Button
                variant={pendingAction.nextStatus === 'disabled' ? 'danger' : 'primary'}
                disabled={actionBusy}
                onClick={confirmAction}
              >
                {actionBusy ? '处理中…' : '确认'}
              </Button>
            </div>
          </DialogContent>
        )}

        {pendingAction?.kind === 'revoke' && (
          <DialogContent
            title="强制下线"
            description={`确认撤销「${pendingAction.user.username}」的全部 ${pendingAction.user.active_sessions} 个活跃登录会话？`}
          >
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={actionBusy} onClick={() => setPendingAction(null)}>
                取消
              </Button>
              <Button variant="danger" disabled={actionBusy} onClick={confirmAction}>
                {actionBusy ? '处理中…' : '确认下线'}
              </Button>
            </div>
          </DialogContent>
        )}
      </DialogRoot>
    </>
  );
}
