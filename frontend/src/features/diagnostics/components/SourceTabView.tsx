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
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-white">
      <div className="shrink-0 border-b border-[#E2E8F0] bg-[#F8FAFC] px-4 py-3">
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              {number !== undefined && (
                <span
                  className={cn(
                    'inline-flex h-5 min-w-5 items-center justify-center rounded-md px-1.5 font-mono text-[11px] font-semibold',
                    cited ? 'bg-[#1D4ED8] text-white' : 'bg-[#E2E8F0] text-[#334155]',
                  )}
                >
                  {number}
                </span>
              )}
              {cited !== undefined && (
                <span className="rounded-md bg-[#E2E8F0]/70 px-1.5 py-0.5 text-[10px] font-medium text-[#475569]">
                  {cited ? '正文引用' : '检索参考'}
                </span>
              )}
              {kbName && (
                <span className="rounded-md bg-emerald-50 px-1.5 py-0.5 text-[10px] font-medium text-emerald-700 ring-1 ring-inset ring-emerald-200/70">
                  {kbName}
                </span>
              )}
            </div>
            <div className="mt-2 flex items-center gap-1.5">
              <FileText aria-hidden="true" className="size-3.5 shrink-0 text-[#64748B]" />
              <h3 className="truncate text-sm font-semibold text-[#0F172A]" title={source.file_name}>
                {source.file_name}
              </h3>
            </div>
            {source.section_path.length > 0 && (
              <div className="mt-1 flex flex-wrap items-center gap-1 text-[11px] text-[#64748B]">
                {source.section_path.map((segment, idx) => (
                  <Fragment key={`${idx}-${segment}`}>
                    {idx > 0 && <ChevronRight aria-hidden="true" className="size-3 shrink-0 text-[#CBD5E1]" />}
                    <span className="break-words">{segment}</span>
                  </Fragment>
                ))}
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={() => void copy(source.content)}
            className="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-lg border border-[#E2E8F0] bg-white px-2.5 py-1 text-[11px] font-medium text-[#475569] transition-colors hover:bg-[#F1F5F9] hover:text-[#0F172A]"
          >
            {copied ? <Check className="size-3 text-emerald-600" /> : <Copy className="size-3" />}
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
