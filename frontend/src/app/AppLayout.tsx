// 登录后的工作台外壳，装配会话导航、知识库更新订阅和当前工作区。

import { useLocation, useNavigate, useParams } from 'react-router-dom';
import { useQueryClient } from '@tanstack/react-query';
import { useAuthStore } from '@/features/auth/store';
import { ConversationWorkspace } from '@/features/conversations/ConversationWorkspace';
import { useCreateThread, useDeleteThread, useRenameThread, useThreadList } from '@/features/conversations/api';
import { ThreadSidebar, type WorkspaceSection } from '@/features/conversations/components/ThreadSidebar';
import { forgetKnowledgeAttachment } from '@/features/conversations/runtime/attachments';
import { useKnowledgeBaseList, useKnowledgeIngestionEvents } from '@/features/knowledge/api';
import { KnowledgeWorkspace } from '@/features/knowledge/components/KnowledgeWorkspace';
import { clearWorkspaceSession } from './session';

export function AppLayout() {
  const { threadId } = useParams<{ threadId?: string }>();
  const location = useLocation();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const activeSection: WorkspaceSection = location.pathname.startsWith('/knowledge') ? 'knowledge' : 'chat';

  const user = useAuthStore((s) => s.user);
  const { data: knowledgeBases = [] } = useKnowledgeBaseList();
  // 工作台复用一条知识库通知连接，跨页面时也能收到后台状态变化。
  useKnowledgeIngestionEvents();
  const threadListQuery = useThreadList();
  const createThreadMutation = useCreateThread();
  const renameThreadMutation = useRenameThread();
  const deleteThreadMutation = useDeleteThread();
  const threads = threadListQuery.data ?? [];
  const activeThread = threads.find((thread) => thread.thread_id === threadId);

  async function handleCreateThread() {
    const created = await createThreadMutation.mutateAsync({});
    navigate(`/threads/${created.thread_id}`);
  }

  async function handleRenameThread(targetId: string, title: string) {
    await renameThreadMutation.mutateAsync({ thread_id: targetId, title });
  }

  // 删除当前会话后回到工作台首页，避免继续查询已删除的 ID。
  async function handleDeleteThread(targetId: string) {
    await deleteThreadMutation.mutateAsync({ thread_id: targetId });
    if (targetId === threadId) {
      navigate('/');
    }
  }

  function handleSelectSection(section: WorkspaceSection) {
    if (section === 'knowledge') {
      navigate('/knowledge');
    } else if (threadId) {
      navigate(`/threads/${threadId}`);
    } else {
      navigate('/');
    }
  }

  function handleLogout() {
    clearWorkspaceSession(queryClient);
    navigate('/login', { replace: true });
  }

  return (
    <div className="flex h-full w-full overflow-hidden bg-[#fbfbfb]">
      <ThreadSidebar
        username={user?.username ?? '未知用户'}
        activeSection={activeSection}
        knowledgeCount={knowledgeBases.length}
        threads={threads}
        activeThreadId={threadId}
        isLoading={threadListQuery.isLoading}
        onSelectSection={handleSelectSection}
        onSelectThread={(id) => navigate(`/threads/${id}`)}
        onCreateThread={() => void handleCreateThread()}
        onRenameThread={(id, title) => void handleRenameThread(id, title)}
        onDeleteThread={(id) => void handleDeleteThread(id)}
        onLogout={handleLogout}
      />

      {activeSection === 'knowledge' ? (
        <KnowledgeWorkspace onKnowledgeBaseDeleted={forgetKnowledgeAttachment} />
      ) : (
        <ConversationWorkspace
          threadId={threadId}
          threadTitle={activeThread?.title}
          knowledgeBases={knowledgeBases}
          onCreateFirstThread={() => void handleCreateThread()}
          onOpenKnowledgeWorkspace={() => navigate('/knowledge')}
        />
      )}
    </div>
  );
}
