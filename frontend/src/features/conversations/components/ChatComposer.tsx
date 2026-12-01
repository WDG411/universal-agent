// 管理消息草稿、键盘提交、知识库挂载和模型配置。运行交给工作区。

import { useState, type KeyboardEvent } from 'react';
import { ArrowUp, BookOpen, Square, X } from 'lucide-react';
import { motion } from 'motion/react';
import type { KnowledgeBaseItem, ModelRole, ModelSelections } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';
import { KnowledgePicker } from './KnowledgePicker';
import { RoleModelSelector } from './RoleModelSelector';

export interface ComposerOptions {
  models: ModelSelections;
  attachedEmbeddingModels: string[];
  embeddingConflict: boolean;
  knowledgeBases: KnowledgeBaseItem[];
  attachedKbIds: string[];
  onSelectModel: (role: ModelRole, model?: string) => void;
  onToggleKnowledgeBase: (kbId: string) => void;
  onOpenKnowledgeWorkspace: () => void;
  onSendMessage: (content: string) => void;
  onStopStreaming: () => void;
}

interface ChatComposerProps extends ComposerOptions {
  isStreaming: boolean;
  isInterrupted: boolean;
}

export function ChatComposer({
  models, attachedEmbeddingModels, embeddingConflict, knowledgeBases, attachedKbIds,
  onSelectModel, onToggleKnowledgeBase, onOpenKnowledgeWorkspace, onSendMessage,
  onStopStreaming, isStreaming, isInterrupted,
}: ChatComposerProps) {
  const [input, setInput] = useState('');
  const attachedKbs = knowledgeBases.filter((kb) => attachedKbIds.includes(kb.kb_id));

  // 发送有效草稿后清空输入。生成中或等待人工输入时阻止新提交。
  function handleSend() {
    const content = input.trim();
    if (content && !isStreaming && !isInterrupted) {
      setInput('');
      onSendMessage(content);
    }
  }

  // 让中文输入法的合成 Enter 保持确认候选词，普通 Enter 才触发发送。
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
      className={cn(isInterrupted && 'mt-2', "rounded-2xl border border-zinc-200/90 bg-white p-2.5 shadow-[0_2px_12px_rgba(0,0,0,0.04)] transition-all focus-within:border-zinc-400 focus-within:shadow-[0_4px_20px_rgba(0,0,0,0.06)]")}
    >
      {attachedKbs.length > 0 && (
        <div className="mb-1.5 flex flex-wrap items-center gap-1.5 px-1.5 pt-0.5">
          {attachedKbs.map((kb) => (
            <span
              key={kb.kb_id}
              className="inline-flex items-center gap-1 rounded-lg border border-emerald-200 bg-emerald-50/70 px-2 py-0.5 text-[11px] font-medium text-emerald-800"
            >
              <BookOpen className="h-3 w-3 text-emerald-600" />
              <span>{kb.name}</span>
              <button
                type="button"
                onClick={() => onToggleKnowledgeBase(kb.kb_id)}
                className="ml-0.5 rounded p-0.5 text-emerald-600 hover:bg-emerald-100 cursor-pointer"
              >
                <X className="h-2.5 w-2.5" />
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
        placeholder={isInterrupted ? '请先回答上方的问题' : '发消息…'}
        className="max-h-40 w-full resize-none bg-transparent px-2 py-1 text-sm leading-relaxed text-zinc-900 placeholder:text-zinc-400 focus:outline-none disabled:cursor-not-allowed disabled:text-zinc-400"
      />

      <div className="mt-1.5 flex items-center justify-between px-1">
        <div className="flex items-center gap-2">
          <KnowledgePicker
            knowledgeBases={knowledgeBases}
            selectedKbIds={attachedKbIds}
            disabled={isStreaming}
            onToggleKb={onToggleKnowledgeBase}
            onOpenWorkspace={onOpenKnowledgeWorkspace}
          />
        </div>
        <div className="flex items-center gap-2">
          <RoleModelSelector
            models={models}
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
              className="flex h-8 w-8 items-center justify-center rounded-full bg-zinc-900 text-white transition-all hover:bg-zinc-700 active:scale-95 cursor-pointer"
            >
              <Square className="h-3 w-3 fill-current" />
            </button>
          ) : (
            <button
              type="button"
              onClick={handleSend}
              disabled={isInterrupted || !input.trim()}
              title="发送"
              className="flex h-8 w-8 items-center justify-center rounded-full bg-blue-600 text-white transition-all hover:bg-blue-700 active:scale-95 disabled:cursor-not-allowed disabled:bg-zinc-200 disabled:text-zinc-400 cursor-pointer"
            >
              <ArrowUp className="h-4 w-4" />
            </button>
          )}
        </div>
      </div>
    </motion.div>
  );
}
