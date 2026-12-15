// 侧边栏来源溯源标签页内容视图：在内置多标签侧边栏中呈现引用证据全文、章节路径与一键复制。

import { Fragment } from 'react';
import { Check, ChevronRight, Copy, FileText } from 'lucide-react';
import ReactMarkdown, { type Components } from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';
import { useClipboardCopy } from '@/shared/hooks/useClipboardCopy';
import { cn } from '@/shared/lib/cn';
import type { SourceTabPayload } from '../store';

const REMARK_PLUGINS = [remarkGfm];
const REHYPE_PLUGINS = [rehypeHighlight];
const SOURCE_MARKDOWN_COMPONENTS: Components = {
  a: ({ href, children }) => (
    <a href={href} target="_blank" rel="noopener noreferrer">
      {children}
    </a>
  ),
};

export function SourceTabView({ payload }: { payload: SourceTabPayload }) {
  const { source, number, kbName, cited } = payload;
  const { copied, copy } = useClipboardCopy(1600);

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-surface-container-lowest dark:bg-surface-container-low">
      <div className="shrink-0 border-b border-outline-variant bg-surface-container-low px-4 py-3 dark:bg-surface-container">
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              {number !== undefined && (
                <span
                  className={cn(
                    'inline-flex h-5 min-w-5 items-center justify-center rounded-md px-1.5 font-mono text-[11px] font-semibold tabular-nums',
                    cited ? 'bg-primary text-on-primary' : 'bg-surface-container-high text-on-surface-variant',
                  )}
                >
                  {number}
                </span>
              )}
              {cited !== undefined && (
                <span className="rounded-full bg-surface-container-high px-2 py-0.5 text-[10px] font-medium text-on-surface-variant">
                  {cited ? '正文引用' : '检索参考'}
                </span>
              )}
              {kbName && (
                <span className="rounded-full border border-success/25 bg-success/12 px-2 py-0.5 text-[10px] font-medium text-success">
                  {kbName}
                </span>
              )}
            </div>
            <div className="mt-2 flex items-center gap-1.5">
              <FileText aria-hidden="true" className="size-3.5 shrink-0 text-on-surface-variant" />
              <h3 className="font-headline truncate text-sm font-semibold text-on-surface" title={source.file_name}>
                {source.file_name}
              </h3>
            </div>
            {source.section_path.length > 0 && (
              <div className="mt-1 flex flex-wrap items-center gap-1 text-[11px] text-on-surface-variant">
                {source.section_path.map((segment, idx) => (
                  <Fragment key={`${idx}-${segment}`}>
                    {idx > 0 && <ChevronRight aria-hidden="true" className="size-3 shrink-0 text-outline" />}
                    <span className="break-words">{segment}</span>
                  </Fragment>
                ))}
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={() => void copy(source.content)}
            className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-full border border-outline-variant bg-surface-container-lowest px-2.5 py-1 text-[11px] font-medium text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface dark:bg-surface-container"
          >
            {copied ? <Check className="size-3 text-success" /> : <Copy className="size-3" />}
            <span>{copied ? '已复制' : '复制'}</span>
          </button>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-3.5 pb-[max(1rem,env(safe-area-inset-bottom))]">
        <div className="markdown-citation break-words">
          <ReactMarkdown remarkPlugins={REMARK_PLUGINS} rehypePlugins={REHYPE_PLUGINS} components={SOURCE_MARKDOWN_COMPONENTS}>
            {source.content}
          </ReactMarkdown>
        </div>
      </div>
    </div>
  );
}
