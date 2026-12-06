// 管理消息草稿、键盘提交、知识库挂载和模型配置。紧凑单行胶囊布局，输入多行时自动增高。

import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { BookOpen, Send, Square, X } from 'lucide-react';
import { motion } from 'motion/react';
import type { KnowledgeBaseItem, ModelRole, ModelSelections } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';
import { KnowledgePicker } from './KnowledgePicker';
import { RoleModelSelector } from './RoleModelSelector';

export interface ComposerOptions {
  models: ModelSelections;
  modelPreferencesPending: boolean;
  attachedEmbeddingModels: string[];
  embeddingConflict: boolean;
  knowledgeBases: KnowledgeBaseItem[];
  attachedKbIds: string[];
  onSelectModel: (role: ModelRole, model: string) => void;
  onToggleKnowledgeBase: (kbId: string) => void;
  onOpenKnowledgeWorkspace: () => void;
  onSendMessage: (content: string) => void;
  onStopStreaming: () => void;
}

interface ChatComposerProps extends ComposerOptions {
  voiceControls?: ReactNode;
  isStreaming: boolean;
  isInterrupted: boolean;
  onFocusInput?: () => void;
}

const MAX_TEXTAREA_HEIGHT = 128;

export function ChatComposer({
  models, attachedEmbeddingModels, embeddingConflict, knowledgeBases, attachedKbIds,
  modelPreferencesPending,
  onSelectModel, onToggleKnowledgeBase, onOpenKnowledgeWorkspace, onSendMessage,
  onStopStreaming, isStreaming, isInterrupted, voiceControls, onFocusInput,
}: ChatComposerProps) {
  const [input, setInput] = useState('');
  const composerRef = useRef<HTMLDivElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const attachedKbs = knowledgeBases.filter((kb) => attachedKbIds.includes(kb.kb_id));

  // 根据内容自适应单行到多行高度，清空后立即还原为单行。
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, MAX_TEXTAREA_HEIGHT)}px`;
  }, [input]);

  function handleFocus() {
    onFocusInput?.();
    // 软键盘动画结束后将输入框滚入可视区底部，避免被遮挡。
    window.setTimeout(() => {
      composerRef.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
    }, 120);
  }

  function handleSend() {
    const content = input.trim();
    if (content && !isStreaming && !isInterrupted && !modelPreferencesPending) {
      setInput('');
      onSendMessage(content);
    }
  }

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.nativeEvent.isComposing) return;
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      handleSend();
    }
  }

  return (
    <motion.div
      ref={composerRef}
      key="composer"
      initial={{ opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: 8 }}
      transition={{ duration: 0.16 }}
      className={cn(
        isInterrupted && 'mt-2',
        'rounded-2xl border border-[#E2E8F0] bg-white px-2 py-1.5 shadow-[0_1px_3px_rgba(15,23,42,0.04)] transition-colors duration-150 focus-within:border-[#1D4ED8] focus-within:ring-2 focus-within:ring-[#1D4ED8]/15 sm:px-2.5 sm:py-2',
      )}
    >
      {attachedKbs.length > 0 && (
        <div className="mb-1.5 flex flex-wrap items-center gap-1.5 px-1">
          {attachedKbs.map((kb) => (
            <span
              key={kb.kb_id}
              className="inline-flex items-center gap-1 rounded-full bg-[#CCFBF1] px-2 py-0.5 text-[11px] font-medium text-[#115E59]"
            >
              <BookOpen className="size-3 text-[#0F766E]" />
              <span className="max-w-36 truncate">{kb.name}</span>
              <button
                type="button"
                aria-label={`移除 ${kb.name}`}
                onClick={() => onToggleKnowledgeBase(kb.kb_id)}
                className="inline-flex size-4 cursor-pointer items-center justify-center rounded-full hover:bg-[#115E59]/10"
              >
                <X className="size-2.5" />
              </button>
            </span>
          ))}
        </div>
      )}

      {/* 全部交互控件与输入域收敛为紧凑单行 */}
      <div className="flex items-end gap-1 sm:gap-1.5">
        <KnowledgePicker
          knowledgeBases={knowledgeBases}
          selectedKbIds={attachedKbIds}
          disabled={isStreaming}
          onToggleKb={onToggleKnowledgeBase}
          onOpenWorkspace={onOpenKnowledgeWorkspace}
        />

        <textarea
          ref={textareaRef}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onFocus={handleFocus}
          onKeyDown={handleKeyDown}
          rows={1}
          disabled={isStreaming || isInterrupted}
          placeholder={isInterrupted ? '请先回答上方的问题' : '输入消息…'}
          className="min-h-8 max-h-32 min-w-0 flex-1 resize-none overflow-y-auto border-0 bg-transparent px-1.5 py-1.5 text-sm leading-5 text-[#0F172A] placeholder:text-[#64748B] focus:outline-none disabled:cursor-not-allowed disabled:text-[#64748B]"
        />

        <div className="flex shrink-0 items-center gap-0.5 sm:gap-1.5">
          {voiceControls}
          <RoleModelSelector
            models={models}
            disabled={modelPreferencesPending}
            attachedEmbeddingModels={attachedEmbeddingModels}
            embeddingConflict={embeddingConflict}
            inProgress={isStreaming || isInterrupted}
            onChange={onSelectModel}
          />
          {isStreaming ? (
            <button
              type="button"
              onClick={onStopStreaming}
              title="停止生成"
              aria-label="停止生成"
              className="inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full bg-[#0F172A] text-xs font-medium text-white transition-colors hover:bg-slate-700 sm:w-auto sm:gap-1.5 sm:px-3.5"
            >
              <Square className="size-3 fill-current" />
              <span className="hidden sm:inline">停止</span>
            </button>
          ) : (
            <button
              type="button"
              onClick={handleSend}
              disabled={isInterrupted || modelPreferencesPending || !input.trim()}
              title="发送"
              aria-label="发送"
              className="inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full bg-[#1D4ED8] text-xs font-medium text-white transition-colors duration-150 hover:bg-[#2563EB] disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-400 sm:w-auto sm:gap-1.5 sm:px-3.5"
            >
              <Send className="size-3.5" />
              <span className="hidden sm:inline">发送</span>
            </button>
          )}
        </div>
      </div>
    </motion.div>
  );
}
