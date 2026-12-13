import { memo } from 'react';
import ReactMarkdown from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';
import { FileText } from 'lucide-react';
import type { CitationRef } from '@/protocol/conversations';

const REMARK_PLUGINS = [remarkGfm];
const REHYPE_PLUGINS = [rehypeHighlight];

interface MarkdownRendererProps {
  content: string;
  citations?: CitationRef[];
  onSelectCitation?: (citation: CitationRef) => void;
}

export const MarkdownRenderer = memo(function MarkdownRenderer({
  content,
  citations,
  onSelectCitation,
}: MarkdownRendererProps) {
  return (
    <div className="space-y-3">
      <div className="markdown-body">
        <ReactMarkdown remarkPlugins={REMARK_PLUGINS} rehypePlugins={REHYPE_PLUGINS}>
          {content}
        </ReactMarkdown>
      </div>

      {citations && citations.length > 0 ? (
        <div className="flex flex-wrap gap-2 border-t border-slate-100 pt-2.5">
          {citations.map((citation) => (
            <button
              key={citation.id}
              type="button"
              onClick={() => onSelectCitation?.(citation)}
              className="group inline-flex max-w-full items-center gap-1.5 rounded-lg border border-slate-200 bg-slate-50 px-2.5 py-1 text-left text-xs text-slate-700 transition-colors hover:border-sky-300 hover:bg-sky-50"
            >
              <span className="flex h-4 w-4 shrink-0 items-center justify-center rounded bg-slate-900 text-[10px] font-semibold text-white">
                {citation.index}
              </span>
              <FileText className="h-3.5 w-3.5 shrink-0 text-slate-400 group-hover:text-sky-600" />
              <span className="truncate font-medium">{citation.doc_title}</span>
              <span className="shrink-0 rounded bg-amber-100 px-1.5 py-0.5 text-[10px] font-medium text-amber-800">
                第 {citation.page_number} 页
              </span>
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
});
