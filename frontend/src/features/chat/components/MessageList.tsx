import { memo, useEffect, useRef } from 'react';
import { Bot, FileText, User, X } from 'lucide-react';
import type { ChatMessage, CitationRef } from '@/protocol/conversations';
import { useChatStore } from '../chatStore';
import { ComplianceAlertCard } from './ComplianceAlertCard';
import { HitlDecisionCard } from './HitlDecisionCard';
import { MarkdownRenderer } from './MarkdownRenderer';

interface MessageRowProps {
  message: ChatMessage;
  onSelectCitation: (citation: CitationRef) => void;
  onDecideHitl: (approvalId: string, decision: 'approved' | 'rejected') => Promise<void>;
}

const MessageRow = memo(function MessageRow({
  message,
  onSelectCitation,
  onDecideHitl,
}: MessageRowProps) {
  const isUser = message.role === 'user';

  return (
    <div className={`flex gap-3 ${isUser ? 'justify-end' : 'justify-start'}`}>
      {!isUser ? (
        <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-slate-900 text-white">
          <Bot className="h-4 w-4" />
        </div>
      ) : null}

      <div
        className={`max-w-[82%] rounded-2xl px-4 py-3 ${
          isUser
            ? 'bg-slate-900 text-sm text-white'
            : 'border border-slate-200 bg-white text-slate-900 shadow-2xs'
        }`}
      >
        {isUser ? (
          <p className="whitespace-pre-wrap leading-relaxed">{message.content}</p>
        ) : message.compliance ? (
          <ComplianceAlertCard compliance={message.compliance} />
        ) : (
          <MarkdownRenderer
            content={message.content}
            citations={message.citations}
            onSelectCitation={onSelectCitation}
          />
        )}

        {message.hitl ? (
          <HitlDecisionCard payload={message.hitl} onDecide={onDecideHitl} />
        ) : null}
      </div>

      {isUser ? (
        <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-slate-200 text-slate-700">
          <User className="h-4 w-4" />
        </div>
      ) : null}
    </div>
  );
});

interface StreamingBubbleProps {
  conversationId: string;
  onSelectCitation: (citation: CitationRef) => void;
}

function StreamingAssistantBubble({
  conversationId,
  onSelectCitation,
}: StreamingBubbleProps) {
  const streaming = useChatStore((state) =>
    state.streaming?.conversationId === conversationId ? state.streaming : null,
  );

  if (!streaming) {
    return null;
  }

  return (
    <div className="flex justify-start gap-3">
      <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-slate-900 text-white">
        <Bot className="h-4 w-4" />
      </div>
      <div className="max-w-[82%] rounded-2xl border border-slate-200 bg-white px-4 py-3 shadow-2xs">
        {streaming.content ? (
          <MarkdownRenderer
            content={streaming.content}
            citations={streaming.citations}
            onSelectCitation={onSelectCitation}
          />
        ) : (
          <span className="inline-flex items-center gap-1.5 text-xs text-slate-400">
            <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-slate-400" />
            正在生成回复
          </span>
        )}
      </div>
    </div>
  );
}

const EMPTY_MESSAGES: ChatMessage[] = [];

interface MessageListProps {
  conversationId: string;
  onDecideHitl: (approvalId: string, decision: 'approved' | 'rejected') => Promise<void>;
}

export function MessageList({ conversationId, onDecideHitl }: MessageListProps) {
  const messages = useChatStore(
    (state) => state.messagesByConversation[conversationId] ?? EMPTY_MESSAGES,
  );
  const highlightedCitation = useChatStore((state) => state.highlightedCitation);
  const setHighlightedCitation = useChatStore((state) => state.setHighlightedCitation);
  const isStreamingHere = useChatStore(
    (state) => state.streaming?.conversationId === conversationId,
  );
  const bottomRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' });
  }, [messages.length, isStreamingHere]);

  return (
    <div className="relative flex flex-1 overflow-hidden">
      <div className="flex-1 overflow-y-auto px-4 py-6 sm:px-8">
        <div className="mx-auto max-w-3xl space-y-5">
          {messages.length === 0 && !isStreamingHere ? (
            <div className="flex flex-col items-center justify-center py-20 text-center">
              <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-slate-900 text-white">
                <Bot className="h-6 w-6" />
              </div>
              <h2 className="mt-4 text-base font-semibold text-slate-900">开始新的对话</h2>
              <p className="mt-1 max-w-md text-xs text-slate-500">
                支持流式知识检索引用、页码高亮定位、人工确认审批与低延迟实时语音通话
              </p>
            </div>
          ) : (
            messages.map((msg) => (
              <MessageRow
                key={msg.id}
                message={msg}
                onSelectCitation={setHighlightedCitation}
                onDecideHitl={onDecideHitl}
              />
            ))
          )}

          <StreamingAssistantBubble
            conversationId={conversationId}
            onSelectCitation={setHighlightedCitation}
          />
          <div ref={bottomRef} />
        </div>
      </div>

      {highlightedCitation ? (
        <aside className="w-80 shrink-0 border-l border-slate-200 bg-white p-4">
          <div className="flex items-center justify-between border-b border-slate-100 pb-3">
            <div className="flex items-center gap-2 text-xs font-semibold text-slate-900">
              <FileText className="h-4 w-4 text-sky-600" />
              <span>引用来源定位</span>
            </div>
            <button
              type="button"
              onClick={() => setHighlightedCitation(null)}
              aria-label="关闭引用预览"
              className="rounded-md p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
          <div className="mt-3 space-y-2.5 text-xs">
            <div className="font-semibold text-slate-900">{highlightedCitation.doc_title}</div>
            <div className="flex items-center gap-2">
              <span className="rounded bg-amber-100 px-1.5 py-0.5 text-[11px] font-medium text-amber-800">
                第 {highlightedCitation.page_number} 页
              </span>
              {highlightedCitation.score !== undefined ? (
                <span className="text-[11px] text-slate-400">
                  相关度 {(highlightedCitation.score * 100).toFixed(1)}%
                </span>
              ) : null}
            </div>
            <div className="rounded-xl border border-amber-200 bg-amber-50/70 p-3 leading-relaxed text-slate-800">
              {highlightedCitation.snippet}
            </div>
          </div>
        </aside>
      ) : null}
    </div>
  );
}
