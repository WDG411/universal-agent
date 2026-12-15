// 登录后的工作台外壳：桌面端常驻侧栏，移动端切换为顶部导航条与带过渡动效的滑出抽屉。

import { lazy, Suspense, useCallback, useEffect, useState } from 'react';
import { Menu, PanelRight } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { useLocation, useNavigate, useParams } from 'react-router-dom';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';
import { AnnouncementBanner } from '@/features/console/AnnouncementBanner';
import { ConversationWorkspace } from '@/features/conversations/ConversationWorkspace';
import {
  useCreateThread,
  useDeleteThread,
  usePinThread,
  useRenameThread,
  useThreadList,
} from '@/features/conversations/api';
import { ThreadSidebar, type WorkspaceSection } from '@/features/conversations/components/ThreadSidebar';
import { forgetKnowledgeAttachment } from '@/features/conversations/runtime/attachments';
import { useDiagnostics } from '@/features/diagnostics/controller';
import { useKnowledgeBaseList, useKnowledgeIngestionEvents } from '@/features/knowledge/api';
import { useAutoSelectDefaultRoles } from '@/features/models/useAutoSelectDefaultRoles';
import { logoutAuthSession } from '@/shared/api/token';
import { ThemeToggleButton } from '@/shared/components/ui/ThemeToggleButton';
import { cn } from '@/shared/lib/cn';
import { clearWorkspaceSession } from './session';

const KnowledgeWorkspace = lazy(() =>
  import('@/features/knowledge/components/KnowledgeWorkspace').then((m) => ({ default: m.KnowledgeWorkspace })),
);

const DRAWER_EASE = [0.2, 0, 0, 1] as const;

export function AppLayout() {
  const { threadId } = useParams<{ threadId?: string }>();
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeSection: WorkspaceSection = location.pathname.startsWith('/knowledge') ? 'knowledge' : 'chat';
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);

  const user = useAuthStore((s) => s.user);
  useAutoSelectDefaultRoles();
  const { isInspectorOpen, toggleInspector } = useDiagnostics();
  const { data: knowledgeBases = [] } = useKnowledgeBaseList();
  useKnowledgeIngestionEvents();
  const threadListQuery = useThreadList();
  const { mutateAsync: createThreadAsync } = useCreateThread();
  const renameThreadMutation = useRenameThread();
  const pinThreadMutation = usePinThread();
  const deleteThreadMutation = useDeleteThread();
  const threads = threadListQuery.data ?? [];
  const activeThread = threads.find((thread) => thread.thread_id === threadId);

  useEffect(() => {
    if (!mobileMenuOpen) return;
    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === 'Escape') {
        setMobileMenuOpen(false);
      }
    }
    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [mobileMenuOpen]);

  function handleOpenNewThread() {
    setMobileMenuOpen(false);
    navigate('/');
  }

  const handleEnsureThread = useCallback(async (): Promise<string> => {
    const created = await createThreadAsync({});
    navigate(`/threads/${created.thread_id}`, { replace: true });
    return created.thread_id;
  }, [createThreadAsync, navigate]);

  const handleOpenKnowledgeWorkspace = useCallback(() => {
    navigate('/knowledge');
  }, [navigate]);

  async function handleRenameThread(targetId: string, title: string) {
    try {
      await renameThreadMutation.mutateAsync({ thread_id: targetId, title });
    } catch (error) {
      toast.error(error instanceof Error ? error.message : '重命名会话失败');
    }
  }

  async function handlePinThread(targetId: string, pinned: boolean) {
    try {
      await pinThreadMutation.mutateAsync({ thread_id: targetId, pinned });
      toast.success(pinned ? '已固定会话' : '已取消固定');
    } catch (error) {
      toast.error(error instanceof Error ? error.message : '更新固定状态失败');
    }
  }

  function handleDeleteThread(targetId: string) {
    if (targetId === threadId) {
      navigate('/');
    }
    deleteThreadMutation.mutate({ thread_id: targetId });
  }

  function handleSelectSection(section: WorkspaceSection) {
    setMobileMenuOpen(false);
    if (section === 'knowledge') {
      navigate('/knowledge');
    } else if (threadId) {
      navigate(`/threads/${threadId}`);
    } else {
      navigate('/');
    }
  }

  async function handleLogout() {
    setMobileMenuOpen(false);
    try {
      await logoutAuthSession();
    } catch (error) {
      toast.error(error instanceof Error ? error.message : '退出失败');
      return;
    }
    clearWorkspaceSession(queryClient);
    navigate('/login', { replace: true });
  }

  const sidebarProps = {
    username: user?.username ?? '未知用户',
    activeSection,
    threads,
    activeThreadId: threadId,
    isLoading: threadListQuery.isLoading,
    onSelectSection: handleSelectSection,
    onSelectThread: (id: string) => {
      setMobileMenuOpen(false);
      navigate(`/threads/${id}`);
    },
    onCreateThread: handleOpenNewThread,
    onRenameThread: (id: string, title: string) => void handleRenameThread(id, title),
    onPinThread: (id: string, pinned: boolean) => void handlePinThread(id, pinned),
    onDeleteThread: handleDeleteThread,
    onOpenConsole: hasPermission(user, PERMISSIONS.CONSOLE_ACCESS)
      ? () => {
          setMobileMenuOpen(false);
          navigate('/console', { state: { returnTo: location.pathname } });
        }
      : undefined,
    onOpenSettings: () => {
      setMobileMenuOpen(false);
      navigate('/settings', { state: { returnTo: location.pathname } });
    },
    onLogout: handleLogout,
  };

  const mobileTitle =
    activeSection === 'knowledge'
      ? '知识库'
      : activeThread?.title || '新对话';

  return (
    <div className="relative flex h-full w-full overflow-hidden bg-background text-on-background">
      {/* 桌面端常驻侧栏 */}
      <ThreadSidebar {...sidebarProps} className="hidden md:flex" />

      {/* 移动端滑出抽屉侧栏 */}
      <AnimatePresence>
        {mobileMenuOpen && (
          <div className="fixed inset-0 z-40 flex md:hidden">
            <motion.div
              aria-hidden="true"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.2, ease: DRAWER_EASE }}
              onClick={() => setMobileMenuOpen(false)}
              className="fixed inset-0 bg-inverse-surface/40 backdrop-blur-[2px] dark:bg-black/60"
            />
            <motion.div
              role="dialog"
              aria-modal="true"
              aria-label="会话列表与导航菜单"
              initial={{ x: '-100%' }}
              animate={{ x: 0 }}
              exit={{ x: '-100%' }}
              transition={{ duration: 0.24, ease: DRAWER_EASE }}
              className="relative z-10 h-full will-change-transform"
            >
              <ThreadSidebar
                {...sidebarProps}
                className="h-full w-[280px] max-w-[85vw] overscroll-contain shadow-float"
              />
            </motion.div>
          </div>
        )}
      </AnimatePresence>

      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        {/* 移动端顶部导航栏 */}
        <header className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-outline-variant bg-surface-container-lowest px-3 md:hidden dark:bg-surface-container-low">
          <button
            type="button"
            aria-label="打开导航菜单"
            aria-expanded={mobileMenuOpen}
            onClick={() => setMobileMenuOpen(true)}
            className="inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full text-on-surface-variant transition-colors active:scale-95 hover:bg-surface-container hover:text-on-surface"
          >
            <Menu aria-hidden="true" className="size-4.5" />
          </button>
          <span className="font-headline truncate text-sm font-semibold text-on-surface">{mobileTitle}</span>
          <div className="flex shrink-0 items-center gap-1">
            <ThemeToggleButton className="size-8" />
            {activeSection === 'chat' ? (
              <button
                type="button"
                aria-label={isInspectorOpen ? '收起右侧面板' : '展开右侧面板'}
                aria-expanded={isInspectorOpen}
                onClick={toggleInspector}
                className={cn(
                  'inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full transition-colors active:scale-95',
                  isInspectorOpen
                    ? 'bg-primary/14 text-primary'
                    : 'text-on-surface-variant hover:bg-surface-container hover:text-on-surface',
                )}
              >
                <PanelRight aria-hidden="true" className="size-4" />
              </button>
            ) : null}
          </div>
        </header>

        <AnnouncementBanner />

        <div className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
          {activeSection === 'knowledge' ? (
            <Suspense
              fallback={
                <div className="flex flex-1 items-center justify-center text-xs text-on-surface-variant">
                  正在加载知识库工作区…
                </div>
              }
            >
              <KnowledgeWorkspace onKnowledgeBaseDeleted={forgetKnowledgeAttachment} />
            </Suspense>
          ) : (
            <ConversationWorkspace
              accountId={user?.id}
              threadId={threadId}
              threadTitle={activeThread?.title}
              knowledgeBases={knowledgeBases}
              onEnsureThread={handleEnsureThread}
              onOpenKnowledgeWorkspace={handleOpenKnowledgeWorkspace}
            />
          )}
        </div>
      </div>
    </div>
  );
}
