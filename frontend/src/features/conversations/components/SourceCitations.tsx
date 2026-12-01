// 呈现编号引用、来源标题与章节路径，并在详细面板展示保存的证据。

import { Fragment, useState } from 'react';
import * as DialogPrimitive from '@radix-ui/react-dialog';
import * as Popover from '@radix-ui/react-popover';
import {
  Check,
  ChevronLeft,
  ChevronRight,
  Copy,
  FileText,
  Maximize2,
  X,
} from 'lucide-react';
import { motion } from 'motion/react';
import ReactMarkdown from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';
import type { KnowledgeSource } from '@/protocol/events';
import { cn } from '@/shared/lib/cn';
import type { OrderedCitation } from '../citations';

function CopyTextButton({
  text,
  label = '复制片段',
}: {
  text: string;
  label?: string;
}) {
  const [copied, setCopied] = useState(false);

  async function handleCopy() {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // 非安全上下文或权限受限时静默降级
    }
  }

  return (
    <button
      type="button"
      onClick={() => void handleCopy()}
      className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium text-zinc-600 transition-colors hover:bg-zinc-200/70 hover:text-zinc-900 cursor-pointer"
    >
      {copied ? (
        <Check className="h-3 w-3 text-emerald-600" />
      ) : (
        <Copy className="h-3 w-3" />
      )}
      <span>{copied ? '已复制' : label}</span>
    </button>
  );
}

function SectionBreadcrumbs({
  sectionPath,
  className,
}: {
  sectionPath: string[];
  className?: string;
}) {
  if (sectionPath.length === 0) return null;
  return (
    <div className={cn('flex flex-wrap items-center gap-1 text-[11px] text-zinc-500', className)}>
      {sectionPath.map((segment, idx) => (
        <Fragment key={`${idx}-${segment}`}>
          {idx > 0 && <ChevronRight aria-hidden="true" className="h-3 w-3 shrink-0 text-zinc-300" />}
          <span className="break-words">{segment}</span>
        </Fragment>
      ))}
    </div>
  );
}

interface InlineCitationProps {
  source: KnowledgeSource;
  number: number;
  kbName?: string;
  onInspect?: (parentId: string) => void;
}

// 在正文邻近位置呈现编号与简短来源，不必将完整证据嵌入回答。
export function InlineCitation({
  source,
  number,
  kbName,
  onInspect,
}: InlineCitationProps) {
  const [open, setOpen] = useState(false);
  const sectionText = source.section_path.join(' › ');
  const tooltip = sectionText
    ? `[${number}] ${source.file_name} · ${sectionText}`
    : `[${number}] ${source.file_name}`;

  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button
          type="button"
          title={tooltip}
          aria-label={`查看来源 ${number}：${source.file_name}`}
          className={cn(
            'mx-0.5 inline-flex h-[1.15rem] min-w-[1.15rem] -translate-y-[0.08em] cursor-pointer items-center justify-center rounded-md px-1.5 align-middle font-mono text-[10px] font-semibold leading-none transition-all',
            'bg-indigo-50 text-indigo-700 ring-1 ring-inset ring-indigo-200/90',
            'hover:bg-indigo-600 hover:text-white hover:ring-indigo-600',
            'data-[state=open]:bg-indigo-600 data-[state=open]:text-white data-[state=open]:ring-indigo-600',
            'focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-indigo-500',
          )}
        >
          {number}
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          aria-label={`来源 ${number} 预览`}
          side="top"
          align="start"
          sideOffset={8}
          collisionPadding={12}
          className="z-50 outline-none"
        >
          <motion.div
            initial={{ opacity: 0, y: 4, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            transition={{ duration: 0.14 }}
            className="w-[min(27rem,calc(100vw-24px))] overflow-hidden rounded-2xl border border-zinc-200/90 bg-white text-zinc-900 shadow-[0_16px_42px_rgba(0,0,0,0.12)]"
          >
            <div className="flex items-start gap-2.5 border-b border-zinc-100 bg-zinc-50/70 px-3.5 py-2.5">
              <span className="mt-0.5 inline-flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md bg-indigo-600 px-1.5 font-mono text-[10px] font-semibold text-white">
                {number}
              </span>
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-1.5">
                  <FileText aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-zinc-400" />
                  <p
                    title={source.file_name}
                    className="truncate text-xs font-semibold leading-5 text-zinc-900"
                  >
                    {source.file_name}
                  </p>
                  {kbName && (
                    <span className="shrink-0 rounded-md bg-zinc-200/70 px-1.5 py-0.5 text-[10px] font-medium text-zinc-600">
                      {kbName}
                    </span>
                  )}
                </div>
                <SectionBreadcrumbs sectionPath={source.section_path} className="mt-0.5" />
              </div>
              <Popover.Close
                aria-label="关闭来源预览"
                className="rounded-lg p-1 text-zinc-400 transition-colors hover:bg-zinc-200/70 hover:text-zinc-800 cursor-pointer"
              >
                <X className="h-3.5 w-3.5" />
              </Popover.Close>
            </div>

            <div className="max-h-60 overflow-y-auto px-3.5 py-3">
              <div className="markdown-citation break-words">
                <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeHighlight]}>
                  {source.content}
                </ReactMarkdown>
              </div>
            </div>

            <div className="flex items-center justify-between border-t border-zinc-100 bg-zinc-50/60 px-2.5 py-1.5">
              <CopyTextButton key={source.parent_id} text={source.content} />
              {onInspect && (
                <button
                  type="button"
                  onClick={() => {
                    setOpen(false);
                    onInspect(source.parent_id);
                  }}
                  className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium text-indigo-600 transition-colors hover:bg-indigo-50 hover:text-indigo-700 cursor-pointer"
                >
                  <Maximize2 className="h-3 w-3" />
                  <span>查看全文</span>
                </button>
              )}
            </div>
          </motion.div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

interface SourceDetailDialogProps {
  items: OrderedCitation[];
  activeId: string | null;
  onSelectId: (parentId: string) => void;
  onClose: () => void;
}

// 允许同一轮的多个引用共用详情区域，内容来自检索时保存的快照。
export function SourceDetailDialog({
  items,
  activeId,
  onSelectId,
  onClose,
}: SourceDetailDialogProps) {
  const activeIndex = activeId ? items.findIndex((item) => item.source.parent_id === activeId) : -1;
  const activeItem = activeIndex >= 0 ? items[activeIndex] : null;

  return (
    <DialogPrimitive.Root open={activeItem !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/35 backdrop-blur-[2px]" />
        <DialogPrimitive.Content className="fixed top-1/2 left-1/2 z-50 flex max-h-[82vh] w-[min(44rem,calc(100vw-24px))] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-2xl border border-zinc-200 bg-white shadow-[0_24px_64px_rgba(0,0,0,0.16)] outline-none">
          {activeItem && (
            <>
              <div className="flex items-start justify-between gap-3 border-b border-zinc-100 bg-zinc-50/70 px-5 py-4">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span
                      className={cn(
                        'inline-flex h-5 min-w-5 items-center justify-center rounded-md px-1.5 font-mono text-[11px] font-semibold',
                        activeItem.cited
                          ? 'bg-indigo-600 text-white'
                          : 'bg-zinc-200 text-zinc-700',
                      )}
                    >
                      {activeItem.number}
                    </span>
                    <span className="rounded-md bg-zinc-200/70 px-1.5 py-0.5 text-[10px] font-medium text-zinc-600">
                      {activeItem.cited ? '正文引用' : '检索参考'}
                    </span>
                    {activeItem.kbName && (
                      <span className="rounded-md bg-emerald-50 px-1.5 py-0.5 text-[10px] font-medium text-emerald-700 ring-1 ring-inset ring-emerald-200/70">
                        {activeItem.kbName}
                      </span>
                    )}
                  </div>

                  <DialogPrimitive.Title className="mt-2 break-words text-sm font-semibold tracking-tight text-zinc-950">
                    {activeItem.source.file_name}
                  </DialogPrimitive.Title>
                  <DialogPrimitive.Description asChild>
                    <div>
                      <SectionBreadcrumbs
                        sectionPath={activeItem.source.section_path}
                        className="mt-1"
                      />
                    </div>
                  </DialogPrimitive.Description>
                </div>

                <DialogPrimitive.Close
                  aria-label="关闭来源详情"
                  className="rounded-lg p-1.5 text-zinc-400 transition-colors hover:bg-zinc-200/70 hover:text-zinc-900 cursor-pointer"
                >
                  <X className="h-4 w-4" />
                </DialogPrimitive.Close>
              </div>

              <div className="flex-1 overflow-y-auto px-6 py-4">
                <div className="markdown-citation break-words">
                  <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeHighlight]}>
                    {activeItem.source.content}
                  </ReactMarkdown>
                </div>
              </div>

              <div className="flex items-center justify-between border-t border-zinc-100 bg-zinc-50/70 px-4 py-2.5">
                <div className="flex items-center gap-3">
                  <CopyTextButton
                    key={activeItem.source.parent_id}
                    text={activeItem.source.content}
                    label="复制原文"
                  />
                  <span className="text-[11px] text-zinc-400">
                    {activeItem.source.content.length} 字
                  </span>
                </div>

                {items.length > 1 && (
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      disabled={activeIndex <= 0}
                      onClick={() => {
                        const prev = items[activeIndex - 1];
                        if (prev) onSelectId(prev.source.parent_id);
                      }}
                      className="inline-flex h-7 items-center gap-0.5 rounded-lg border border-zinc-200 bg-white px-2 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-40 cursor-pointer"
                    >
                      <ChevronLeft className="h-3.5 w-3.5" />
                      <span>上一条</span>
                    </button>
                    <span className="min-w-10 text-center font-mono text-[11px] text-zinc-500">
                      {activeIndex + 1} / {items.length}
                    </span>
                    <button
                      type="button"
                      disabled={activeIndex >= items.length - 1}
                      onClick={() => {
                        const next = items[activeIndex + 1];
                        if (next) onSelectId(next.source.parent_id);
                      }}
                      className="inline-flex h-7 items-center gap-0.5 rounded-lg border border-zinc-200 bg-white px-2 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-40 cursor-pointer"
                    >
                      <span>下一条</span>
                      <ChevronRight className="h-3.5 w-3.5" />
                    </button>
                  </div>
                )}
              </div>
            </>
          )}
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}
