// 登录后的工作台外壳，装配会话导航、知识库更新订阅和当前工作区。

import { toast } from 'sonner';  // 向用户报告注销失败。
import { useLocation, useNavigate, useParams } from 'react-router-dom';  // 匹配路由并处理页面导航。
import { useQueryClient } from '@tanstack/react-query';  // 管理服务端数据缓存、查询和变更。
import { hasPermission, PERMISSIONS } from '@/features/auth/permissions';
import { useAuthStore } from '@/features/auth/store';  // 引入 @/features/auth/store 提供的能力。
import { AnnouncementBanner } from '@/features/console/AnnouncementBanner';
import { ConversationWorkspace } from '@/features/conversations/ConversationWorkspace';  // 引入 @/features/conversations/ConversationWorkspace 提供的能力。
import { useCreateThread, useDeleteThread, useRenameThread, useThreadList } from '@/features/conversations/api';  // 引入 @/features/conversations/api 提供的能力。
import { ThreadSidebar, type WorkspaceSection } from '@/features/conversations/components/ThreadSidebar';  // 引入 @/features/conversations/components/ThreadSidebar 提供的能力。
import { forgetKnowledgeAttachment } from '@/features/conversations/runtime/attachments';  // 引入 @/features/conversations/runtime/attachments 提供的能力。
import { useKnowledgeBaseList, useKnowledgeIngestionEvents } from '@/features/knowledge/api';  // 引入 @/features/knowledge/api 提供的能力。
import { KnowledgeWorkspace } from '@/features/knowledge/components/KnowledgeWorkspace';  // 引入 @/features/knowledge/components/KnowledgeWorkspace 提供的能力。
import { logoutAuthSession } from '@/shared/api/token';  // 用户退出时通知后端撤销 JWT。
import { clearWorkspaceSession } from './session';  // 引入 ./session 提供的能力。

export function AppLayout() {  // 声明 AppLayout 的调用入口及其输入约定。
  const { threadId } = useParams<{ threadId?: string }>();  // 补全当前数据结构或表达式的这一项。
  const location = useLocation();  // 从 Hook 取得并跟踪 location。
  const navigate = useNavigate();  // 从 Hook 取得并跟踪 navigate。
  const queryClient = useQueryClient();  // 从 Hook 取得并跟踪访问与失效服务端数据缓存。
  const activeSection: WorkspaceSection = location.pathname.startsWith('/knowledge') ? 'knowledge' : 'chat';  // 计算或保存 activeSection。

  const user = useAuthStore((s) => s.user);  // 从 Hook 取得并跟踪 user。
  const { data: knowledgeBases = [] } = useKnowledgeBaseList();  // 补全当前数据结构或表达式的这一项。
  // 工作台复用一条知识库通知连接，跨页面时也能收到后台状态变化。
  useKnowledgeIngestionEvents();  // 执行 useKnowledgeIngestionEvents，更新或消费当前数据。
  const threadListQuery = useThreadList();  // 从 Hook 取得并跟踪 threadListQuery。
  const createThreadMutation = useCreateThread();  // 从 Hook 取得并跟踪 createThreadMutation。
  const renameThreadMutation = useRenameThread();  // 从 Hook 取得并跟踪 renameThreadMutation。
  const deleteThreadMutation = useDeleteThread();  // 从 Hook 取得并跟踪 deleteThreadMutation。
  const threads = threadListQuery.data ?? [];  // 计算或保存 threads。
  const activeThread = threads.find((thread) => thread.thread_id === threadId);  // 计算或保存 activeThread。

  async function handleCreateThread() {  // 声明 handleCreateThread 的调用入口及其输入约定。
    const created = await createThreadMutation.mutateAsync({});  // 计算或保存 created。
    navigate(`/threads/${created.thread_id}`);  // 执行 navigate，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。

  async function handleRenameThread(targetId: string, title: string) {  // 声明 handleRenameThread 的调用入口及其输入约定。
    await renameThreadMutation.mutateAsync({ thread_id: targetId, title });  // 等待此异步操作完成再继续。
  }  // 结束或衔接当前声明、表达式或组件参数。

  // 删除当前会话后回到工作台首页，避免继续查询已删除的 ID。
  async function handleDeleteThread(targetId: string) {  // 声明 handleDeleteThread 的调用入口及其输入约定。
    await deleteThreadMutation.mutateAsync({ thread_id: targetId });  // 等待此异步操作完成再继续。
    if (targetId === threadId) {  // 仅在当前条件满足时执行后续逻辑。
      navigate('/');  // 执行 navigate，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  function handleSelectSection(section: WorkspaceSection) {  // 声明 handleSelectSection 的调用入口及其输入约定。
    if (section === 'knowledge') {  // 仅在当前条件满足时执行后续逻辑。
      navigate('/knowledge');  // 执行 navigate，更新或消费当前数据。
    } else if (threadId) {  // 前面的条件未满足时处理替代路径。
      navigate(`/threads/${threadId}`);  // 执行 navigate，更新或消费当前数据。
    } else {  // 前面的条件未满足时处理替代路径。
      navigate('/');  // 执行 navigate，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  async function handleLogout() {  // 退出当前登录会话。
    try {  // 先完成服务端撤销。
      await logoutAuthSession();  // 关闭该会话已打开的流。
    } catch (error) {  // 网络故障时由用户决定是否重试。
      toast.error(error instanceof Error ? error.message : '退出失败');  // 显示可恢复错误。
      return;  // 保留可重试的会话状态。
    }  // 确认后端注销成功后再清理。
    clearWorkspaceSession(queryClient);  // 执行 clearWorkspaceSession，更新或消费当前数据。
    navigate('/login', { replace: true });  // 执行 navigate，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <div className="flex h-full w-full overflow-hidden bg-[#f8fafc]">{/* 用容器组织本组内容和布局。 */}
      <ThreadSidebar /* 渲染 ThreadSidebar 组件或元素。 */
        username={user?.username ?? '未知用户'} /* 提供 username 的值或类型约束。 */
        activeSection={activeSection} /* 提供 activeSection 的值或类型约束。 */
        threads={threads} /* 提供 threads 的值或类型约束。 */
        activeThreadId={threadId} /* 提供 activeThreadId 的值或类型约束。 */
        isLoading={threadListQuery.isLoading} /* 提供 isLoading 的值或类型约束。 */
        onSelectSection={handleSelectSection} /* 将 onSelectSection 交给此控件处理交互。 */
        onSelectThread={(id) => navigate(`/threads/${id}`)} /* 将 onSelectThread 交给此控件处理交互。 */
        onCreateThread={() => void handleCreateThread()} /* 将 onCreateThread 交给此控件处理交互。 */
        onRenameThread={(id, title) => void handleRenameThread(id, title)} /* 将 onRenameThread 交给此控件处理交互。 */
        onDeleteThread={(id) => void handleDeleteThread(id)} /* 将 onDeleteThread 交给此控件处理交互。 */
        onOpenConsole={
          hasPermission(user, PERMISSIONS.CONSOLE_ACCESS)
            ? () => navigate('/console', { state: { returnTo: location.pathname } })
            : undefined
        }
        onOpenSettings={() => navigate('/settings', { state: { returnTo: location.pathname } })}
        onLogout={handleLogout} /* 将 onLogout 交给此控件处理交互。 */
      />{/* 结束或衔接当前声明、表达式或组件参数。 */}

      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        <AnnouncementBanner />
        <div className="flex min-h-0 min-w-0 flex-1 overflow-hidden">
          {activeSection === 'knowledge' ? (  // 补全当前数据结构或表达式的这一项。
            <KnowledgeWorkspace onKnowledgeBaseDeleted={forgetKnowledgeAttachment} />  // 渲染 KnowledgeWorkspace 组件或元素。
          ) : (  // 补全当前数据结构或表达式的这一项。
            <ConversationWorkspace /* 渲染 ConversationWorkspace 组件或元素。 */
              accountId={user?.id}
              threadId={threadId} /* 提供 threadId 的值或类型约束。 */
              threadTitle={activeThread?.title} /* 提供 threadTitle 的值或类型约束。 */
              knowledgeBases={knowledgeBases} /* 提供 knowledgeBases 的值或类型约束。 */
              onCreateFirstThread={() => void handleCreateThread()} /* 将 onCreateFirstThread 交给此控件处理交互。 */
              onOpenKnowledgeWorkspace={() => navigate('/knowledge')} /* 将 onOpenKnowledgeWorkspace 交给此控件处理交互。 */
            />  // 结束或衔接当前声明、表达式或组件参数。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>
      </div>
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
