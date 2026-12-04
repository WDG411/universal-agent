// 管理消息草稿、键盘提交、知识库挂载和模型配置。运行交给工作区。

import { useState, type KeyboardEvent, type ReactNode } from 'react';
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
}

export function ChatComposer({
  models, attachedEmbeddingModels, embeddingConflict, knowledgeBases, attachedKbIds,
  modelPreferencesPending,
  onSelectModel, onToggleKnowledgeBase, onOpenKnowledgeWorkspace, onSendMessage,
  onStopStreaming, isStreaming, isInterrupted, voiceControls,
}: ChatComposerProps) {
  const [input, setInput] = useState('');
  const attachedKbs = knowledgeBases.filter((kb) => attachedKbIds.includes(kb.kb_id));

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
        'rounded-2xl border border-[#E2E8F0] bg-white p-3 transition-colors duration-150 focus-within:border-[#1D4ED8] focus-within:ring-2 focus-within:ring-[#1D4ED8]/15',
      )}
    >
      {attachedKbs.length > 0 && (
        <div className="mb-2 flex flex-wrap items-center gap-1.5">
          {attachedKbs.map((kb) => (
            <span
              key={kb.kb_id}
              className="inline-flex items-center gap-1 rounded-full bg-[#CCFBF1] px-2.5 py-0.5 text-[11px] font-medium text-[#115E59]"
            >
              <BookOpen className="size-3 text-[#0F766E]" />
              <span>{kb.name}</span>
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

      <textarea
        value={input}
        onChange={(e) => setInput(e.target.value)}
        onKeyDown={handleKeyDown}
        rows={2}
        disabled={isStreaming || isInterrupted}
        placeholder={isInterrupted ? '请先回答上方的问题' : '输入消息或 ReAct 调试指令，Enter 发送…'}
        className="max-h-40 w-full resize-none border-0 bg-transparent px-1 py-0.5 text-sm leading-relaxed text-[#0F172A] placeholder:text-[#64748B] focus:outline-none disabled:cursor-not-allowed disabled:text-[#64748B]"
      />

      <div className="mt-2 flex flex-wrap items-center justify-between gap-2 pt-1">
        <div className="flex items-center gap-1.5">
          <KnowledgePicker
            knowledgeBases={knowledgeBases}
            selectedKbIds={attachedKbIds}
            disabled={isStreaming}
            onToggleKb={onToggleKnowledgeBase}
            onOpenWorkspace={onOpenKnowledgeWorkspace}
          />
          {voiceControls}
        </div>
        <div className="flex items-center gap-2">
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
              className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-full bg-[#0F172A] px-3.5 text-xs font-medium text-white transition-colors hover:bg-slate-700"
            >
              <Square className="size-3 fill-current" />
              <span>停止</span>
            </button>
          ) : (
            <button
              type="button"
              onClick={handleSend}
              disabled={isInterrupted || modelPreferencesPending || !input.trim()}
              title="发送"
              className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-full bg-[#1D4ED8] px-4 text-xs font-medium text-white transition-colors duration-150 hover:bg-[#2563EB] disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-400"
            >
              <Send className="size-3.5" />
              <span>发送</span>
            </button>
          )}
        </div>
      </div>
    </motion.div>
  );
}
