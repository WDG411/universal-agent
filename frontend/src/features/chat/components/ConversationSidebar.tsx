import { Link } from 'react-router-dom';
import {
  BookOpen,
  Cpu,
  LogOut,
  MessageSquarePlus,
  Pin,
  PinOff,
  Settings2,
  Trash2,
} from 'lucide-react';
import { useAuthStore } from '@/features/auth/authStore';
import { useChatStore } from '../chatStore';

interface ConversationSidebarProps {
  onCreateConversation: () => void;
  onTogglePin: (conversationId: string, nextPinned: boolean) => void;
  onDeleteConversation: (conversationId: string) => void;
}

export function ConversationSidebar({
  onCreateConversation,
  onTogglePin,
  onDeleteConversation,
}: ConversationSidebarProps) {
  const conversations = useChatStore((state) => state.conversations);
  const activeConversationId = useChatStore((state) => state.activeConversationId);
  const setActiveConversationId = useChatStore((state) => state.setActiveConversationId);
  const user = useAuthStore((state) => state.user);
  const clearSession = useAuthStore((state) => state.clearSession);

  return (
    <aside className="flex h-full w-68 shrink-0 flex-col border-r border-slate-200 bg-white">
      <div className="flex items-center justify-between border-b border-slate-100 px-4 py-3.5">
        <span className="text-sm font-semibold text-slate-900">Universal Agent</span>
        <button
          type="button"
          onClick={onCreateConversation}
          className="inline-flex items-center gap-1 rounded-lg bg-slate-900 px-2.5 py-1.5 text-xs font-medium text-white hover:bg-slate-800"
        >
          <MessageSquarePlus className="h-3.5 w-3.5" />
          新对话
        </button>
      </div>

      <div className="flex-1 space-y-1 overflow-y-auto px-2.5 py-3">
        {conversations.length === 0 ? (
          <div className="px-3 py-8 text-center text-xs text-slate-400">
            暂无历史会话
          </div>
        ) : (
          conversations.map((item) => {
            const isActive = item.id === activeConversationId;
            return (
              <div
                key={item.id}
                className={`group flex items-center justify-between gap-1 rounded-xl px-3 py-2 text-sm transition-colors ${
                  isActive
                    ? 'bg-slate-900 text-white'
                    : 'text-slate-700 hover:bg-slate-100'
                }`}
              >
                <button
                  type="button"
                  onClick={() => setActiveConversationId(item.id)}
                  className="min-w-0 flex-1 text-left"
                >
                  <div className="flex items-center gap-1.5">
                    {item.pinned ? (
                      <Pin
                        className={`h-3 w-3 shrink-0 ${
                          isActive ? 'text-amber-300' : 'text-amber-500'
                        }`}
                      />
                    ) : null}
                    <span className="truncate text-xs font-medium">{item.title}</span>
                  </div>
                  {item.last_message_preview ? (
                    <p
                      className={`mt-0.5 truncate text-[11px] ${
                        isActive ? 'text-slate-300' : 'text-slate-400'
                      }`}
                    >
                      {item.last_message_preview}
                    </p>
                  ) : null}
                </button>

                <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover:opacity-100">
                  <button
                    type="button"
                    onClick={() => onTogglePin(item.id, !item.pinned)}
                    aria-label={item.pinned ? '取消置顶' : '置顶会话'}
                    className={`rounded-md p-1 ${
                      isActive ? 'hover:bg-white/15' : 'hover:bg-slate-200'
                    }`}
                  >
                    {item.pinned ? (
                      <PinOff className="h-3.5 w-3.5" />
                    ) : (
                      <Pin className="h-3.5 w-3.5" />
                    )}
                  </button>
                  <button
                    type="button"
                    onClick={() => onDeleteConversation(item.id)}
                    aria-label="删除会话"
                    className={`rounded-md p-1 ${
                      isActive
                        ? 'hover:bg-rose-500/30 hover:text-rose-200'
                        : 'hover:bg-rose-100 hover:text-rose-600'
                    }`}
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            );
          })
        )}
      </div>

      <div className="space-y-1 border-t border-slate-100 p-2.5">
        <Link
          to="/knowledge"
          className="flex items-center gap-2 rounded-lg px-3 py-2 text-xs font-medium text-slate-600 hover:bg-slate-100 hover:text-slate-900"
        >
          <BookOpen className="h-4 w-4" />
          知识库工作区
        </Link>
        <Link
          to="/models"
          className="flex items-center gap-2 rounded-lg px-3 py-2 text-xs font-medium text-slate-600 hover:bg-slate-100 hover:text-slate-900"
        >
          <Cpu className="h-4 w-4" />
          模型与 API 配置
        </Link>
        {user?.role === 'admin' ? (
          <Link
            to="/console"
            className="flex items-center gap-2 rounded-lg px-3 py-2 text-xs font-medium text-slate-600 hover:bg-slate-100 hover:text-slate-900"
          >
            <Settings2 className="h-4 w-4" />
            管理员控制台
          </Link>
        ) : null}

        <div className="mt-2 flex items-center justify-between rounded-lg bg-slate-50 px-3 py-2">
          <div className="min-w-0">
            <div className="truncate text-xs font-medium text-slate-800">
              {user?.display_name ?? user?.username ?? '已登录用户'}
            </div>
            <div className="truncate text-[11px] text-slate-400">{user?.email ?? ''}</div>
          </div>
          <button
            type="button"
            onClick={clearSession}
            aria-label="退出登录"
            className="rounded-md p-1.5 text-slate-500 hover:bg-slate-200 hover:text-slate-900"
          >
            <LogOut className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </aside>
  );
}
