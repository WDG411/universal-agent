// 展示当前用户可调用的知识库。切换挂载会改变下一条消息的检索范围（使用暖陶土语义令牌，零绿色）。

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
          title="知识库"
          aria-label={count > 0 ? `知识库（已选 ${count} 个）` : '知识库'}
          className={cn(
            'relative inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full border text-xs font-medium transition-all disabled:cursor-not-allowed disabled:opacity-50 sm:w-auto sm:gap-1.5 sm:px-2.5',
            count > 0
              ? 'border-primary/30 bg-primary/12 text-primary hover:bg-primary/18'
              : 'border-transparent bg-transparent text-on-surface-variant hover:bg-surface-container hover:text-on-surface sm:border-outline-variant sm:bg-surface-container-low sm:hover:border-outline',
          )}
        >
          <BookOpen className={cn('size-4 sm:size-3.5', count > 0 ? 'text-primary' : 'text-on-surface-variant')} />
          <span className="hidden sm:inline">知识库</span>
          {count > 0 && (
            <span className="absolute -top-1 -right-1 flex size-4 items-center justify-center rounded-full bg-primary font-mono text-[10px] font-semibold tabular-nums text-on-primary sm:static sm:size-auto sm:px-1.5 sm:py-0.2">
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
            className="w-76 max-w-[calc(100vw-1.5rem)] overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest p-1.5 shadow-float dark:bg-surface-container-low"
          >
            <div className="flex items-center justify-between px-2.5 py-1.5">
              <span className="text-[11px] font-medium text-on-surface-variant">挂载对话检索知识库</span>
              <button
                type="button"
                onClick={() => {
                  setOpen(false);
                  onOpenWorkspace();
                }}
                className="inline-flex cursor-pointer items-center gap-0.5 text-[11px] font-medium text-primary hover:underline"
              >
                <span>管理文档</span>
                <ArrowUpRight className="h-3 w-3" />
              </button>
            </div>

            {knowledgeBases.length === 0 ? (
              <div className="px-3 py-6 text-center text-xs text-on-surface-variant">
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
                        'flex w-full cursor-pointer items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors',
                        active ? 'bg-primary/10' : 'hover:bg-surface-container',
                      )}
                    >
                      <div
                        className={cn(
                          'mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-[5px] border transition-colors',
                          active
                            ? 'border-primary bg-primary text-on-primary'
                            : 'border-outline bg-surface-container-lowest dark:bg-surface-container',
                        )}
                      >
                        {active && <Check className="h-3 w-3 stroke-[2.5]" />}
                      </div>
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-semibold text-on-surface">{kb.name}</div>
                        <div className="mt-0.5 flex items-center gap-2 text-[11px] text-on-surface-variant">
                          <span className="inline-flex items-center gap-1">
                            <Layers className="h-3 w-3 text-on-surface-variant/70" />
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
