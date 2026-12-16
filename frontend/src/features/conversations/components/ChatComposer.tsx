// 管理消息草稿、键盘提交、知识库挂载和模型配置。悬浮暖纸面/炭黑药丸布局，输入多行时自动增高。

import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { ArrowUp, BookOpen, Square, X } from 'lucide-react';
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
  knowledgeEnabled?: boolean;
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
  models, attachedEmbeddingModels, embeddingConflict, knowledgeEnabled = true, knowledgeBases, attachedKbIds,
  modelPreferencesPending,
  onSelectModel, onToggleKnowledgeBase, onOpenKnowledgeWorkspace, onSendMessage,
  onStopStreaming, isStreaming, isInterrupted, voiceControls, onFocusInput,
}: ChatComposerProps) {
  const [input, setInput] = useState('');
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const attachedKbs = knowledgeEnabled
    ? knowledgeBases.filter((kb) => attachedKbIds.includes(kb.kb_id))
    : [];

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, MAX_TEXTAREA_HEIGHT)}px`;
  }, [input]);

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
      key="composer"
      initial={{ opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      exit={{ opacity: 0, y: 8 }}
      transition={{ duration: 0.16 }}
      className={cn(
        isInterrupted && 'mt-2',
        'rounded-2xl border border-outline-variant bg-surface-container-lowest px-2.5 py-2 shadow-float transition-colors duration-150 focus-within:border-primary focus-within:ring-2 focus-within:ring-primary/15 sm:px-3 sm:py-2.5 dark:bg-surface-container-low',
      )}
    >
      {attachedKbs.length > 0 && (
        <div className="mb-1.5 flex flex-wrap items-center gap-1.5 px-1">
          {attachedKbs.map((kb) => (
            <span
              key={kb.kb_id}
              className="inline-flex items-center gap-1 rounded-full border border-primary/25 bg-primary/10 px-2.5 py-0.5 text-[11px] font-medium text-primary"
            >
              <BookOpen className="size-3" />
              <span className="max-w-36 truncate">{kb.name}</span>
              <button
                type="button"
                aria-label={`移除 ${kb.name}`}
                onClick={() => onToggleKnowledgeBase(kb.kb_id)}
                className="inline-flex size-4 cursor-pointer items-center justify-center rounded-full hover:bg-primary/15"
              >
                <X className="size-2.5" />
              </button>
            </span>
          ))}
        </div>
      )}

      <div className="flex items-end gap-1 sm:gap-1.5">
        {knowledgeEnabled && (
          <KnowledgePicker
            knowledgeBases={knowledgeBases}
            selectedKbIds={attachedKbIds}
            disabled={isStreaming}
            onToggleKb={onToggleKnowledgeBase}
            onOpenWorkspace={onOpenKnowledgeWorkspace}
          />
        )}

        <textarea
          ref={textareaRef}
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onFocus={onFocusInput}
          onKeyDown={handleKeyDown}
          rows={1}
          disabled={isStreaming || isInterrupted}
          placeholder={isInterrupted ? '请先回答上方的问题' : '输入消息…'}
          className="min-h-8 max-h-32 min-w-0 flex-1 resize-none overflow-y-auto border-0 bg-transparent px-1.5 py-1.5 text-sm leading-5 text-on-surface placeholder:text-on-surface-variant/65 focus:outline-none disabled:cursor-not-allowed disabled:text-on-surface-variant/50"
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
              className="inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full bg-inverse-surface text-xs font-medium text-inverse-on-surface transition-opacity hover:opacity-90 sm:w-auto sm:gap-1.5 sm:px-3.5"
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
              className="inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full bg-primary text-xs font-medium text-on-primary shadow-subtle transition-colors duration-150 hover:bg-primary-container hover:text-on-primary-container disabled:cursor-not-allowed disabled:bg-surface-container-high disabled:text-on-surface-variant/50 disabled:shadow-none sm:w-auto sm:gap-1.5 sm:px-3.5"
            >
              <ArrowUp className="size-4" />
              <span className="hidden sm:inline">发送</span>
            </button>
          )}
        </div>
      </div>
    </motion.div>
  );
}
