// 展示当前用户可调用的知识库。切换挂载会改变下一条消息的检索范围。

import { useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { ArrowUpRight, BookOpen, Check, Layers } from 'lucide-react';
import { motion } from 'motion/react';
import type { KnowledgeBaseItem } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';

interface KnowledgePickerProps {
  knowledgeBases: KnowledgeBaseItem[];
  selectedKbIds: string[];
  disabled?: boolean;
  onToggleKb: (kbId: string) => void;
  onOpenWorkspace: () => void;
}

export function KnowledgePicker({
  knowledgeBases = [],
  selectedKbIds = [],
  disabled,
  onToggleKb,
  onOpenWorkspace,
}: KnowledgePickerProps) {
  const [open, setOpen] = useState(false);
  const count = selectedKbIds.length;

  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button
          type="button"
          disabled={disabled}
          className={cn(
            'inline-flex h-7 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-all cursor-pointer disabled:cursor-not-allowed disabled:opacity-50',
            count > 0
              ? 'border-emerald-200 bg-emerald-50/80 text-emerald-800 hover:bg-emerald-100/70'
              : 'border-zinc-200/80 bg-zinc-50/70 text-zinc-600 hover:border-zinc-300 hover:bg-zinc-100 hover:text-zinc-900',
          )}
        >
          <BookOpen className={cn('h-3.5 w-3.5', count > 0 ? 'text-emerald-600' : 'text-zinc-500')} />
          <span>知识库</span>
          {count > 0 && (
            <span className="rounded-full bg-emerald-600 px-1.5 py-0.2 text-[10px] font-semibold text-white">
              {count}
            </span>
          )}
        </button>
      </Popover.Trigger>

      <Popover.Portal>
        <Popover.Content align="start" side="top" sideOffset={8} className="z-50 outline-none">
          <motion.div
            initial={{ opacity: 0, y: 4, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            transition={{ duration: 0.14 }}
            className="w-76 overflow-hidden rounded-2xl border border-zinc-200/90 bg-white p-1.5 shadow-[0_12px_36px_rgba(0,0,0,0.1)]"
          >
            <div className="flex items-center justify-between px-2.5 py-1.5">
              <span className="text-[11px] font-medium text-zinc-500">挂载对话检索知识库</span>
              <button
                type="button"
                onClick={() => {
                  setOpen(false);
                  onOpenWorkspace();
                }}
                className="inline-flex items-center gap-0.5 text-[11px] font-medium text-indigo-600 hover:text-indigo-700 cursor-pointer"
              >
                <span>管理文档</span>
                <ArrowUpRight className="h-3 w-3" />
              </button>
            </div>

            {knowledgeBases.length === 0 ? (
              <div className="px-3 py-6 text-center text-xs text-zinc-400">
                暂无知识库，点击右上角前往创建
              </div>
            ) : (
              <div className="max-h-60 space-y-0.5 overflow-y-auto">
                {knowledgeBases.map((kb) => {
                  const active = selectedKbIds.includes(kb.kb_id);
                  return (
                    <button
                      key={kb.kb_id}
                      type="button"
                      onClick={() => onToggleKb(kb.kb_id)}
                      className={cn(
                        'flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors cursor-pointer',
                        active ? 'bg-emerald-50/70' : 'hover:bg-zinc-50',
                      )}
                    >
                      <div
                        className={cn(
                          'mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-[5px] border transition-colors',
                          active
                            ? 'border-emerald-600 bg-emerald-600 text-white'
                            : 'border-zinc-300 bg-white',
                        )}
                      >
                        {active && <Check className="h-3 w-3 stroke-[2.5]" />}
                      </div>
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-semibold text-zinc-900">{kb.name}</div>
                        <div className="mt-0.5 flex items-center gap-2 text-[11px] text-zinc-500">
                          <span className="inline-flex items-center gap-1">
                            <Layers className="h-3 w-3 text-zinc-400" />
                            {(kb.documents ?? []).length} 篇文档
                          </span>
                          <span>·</span>
                          <span>{kb.config.hybrid_bm25 ? '混合检索' : '稠密向量'}</span>
                        </div>
                      </div>
                    </button>
                  );
                })}
              </div>
            )}
          </motion.div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
