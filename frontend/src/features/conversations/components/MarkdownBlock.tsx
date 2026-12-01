// 渲染公开正文及引用摘录。内部引用跳转到证据面板，代码块提供复制。

import { isValidElement, useState, type ReactNode } from 'react';
import { Check, Copy } from 'lucide-react';
import ReactMarkdown from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';

import type { KnowledgeSource } from '@/protocol/events';
import { InlineCitation } from './SourceCitations';

interface MarkdownBlockProps {
  content: string;
  sources?: ReadonlyMap<string, KnowledgeSource>;
  sourceNumbers?: ReadonlyMap<string, number>;
  kbNameMap?: ReadonlyMap<string, string>;
  onInspectSource?: (parentId: string) => void;
}

// 递归提取代码块文本，避免复制高亮产生的标签。
function extractCodeText(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') {
    return String(node);
  }
  if (Array.isArray(node)) {
    return node.map(extractCodeText).join('');
  }
  if (isValidElement<{ children?: ReactNode }>(node)) {
    return extractCodeText(node.props.children);
  }
  return '';
}

function CodePreBlock({ children }: { children?: ReactNode }) {
  const [copied, setCopied] = useState(false);

  let language = 'code';
  if (isValidElement<{ className?: string }>(children) && children.props.className) {
    const match = /language-([\w-]+)/.exec(children.props.className);
    if (match?.[1]) {
      language = match[1];
    }
  }

  async function handleCopy() {
    const raw = extractCodeText(children).replace(/\n$/, '');
    if (!raw) return;
    try {
      await navigator.clipboard.writeText(raw);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // 非安全上下文或权限受限时静默降级，避免未捕获 Promise 异常
    }
  }

  return (
    <div className="group relative my-3 overflow-hidden rounded-xl border border-zinc-800 bg-[#0d1117]">
      <div className="flex items-center justify-between border-b border-zinc-800/80 bg-zinc-900/90 px-3.5 py-1.5 text-[11px] text-zinc-400">
        <span className="font-mono">{language}</span>
        <button
          type="button"
          onClick={() => void handleCopy()}
          className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100 cursor-pointer"
        >
          {copied ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}
          <span>{copied ? '已复制' : '复制'}</span>
        </button>
      </div>
      <pre className="!m-0 !rounded-none !border-0 !bg-transparent p-3.5 text-[13px] leading-relaxed">
        {children}
      </pre>
    </div>
  );
}

// 将可见的 Markdown 与当前轮的来源预览接起来。
export function MarkdownBlock({
  content,
  sources,
  sourceNumbers,
  kbNameMap,
  onInspectSource,
}: MarkdownBlockProps) {
  const resolvedNumbers =
    sourceNumbers ?? new Map(Array.from(sources?.keys() ?? [], (id, index) => [id, index + 1]));

  return (
    <div className="markdown-body break-words text-sm text-zinc-900">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        rehypePlugins={[rehypeHighlight]}
        components={{
          a: ({ href, children }) => {
            if (!href?.startsWith('#source-')) {
              return (
                <a href={href} target="_blank" rel="noreferrer">
                  {children}
                </a>
              );
            }
            const id = href.slice('#source-'.length);
            const source = sources?.get(id);
            const number = resolvedNumbers.get(id);
            return source && number != null ? (
              <InlineCitation
                source={source}
                number={number}
                kbName={kbNameMap?.get(source.kb_id)}
                onInspect={onInspectSource}
              />
            ) : null;
          },
          pre: ({ children }) => <CodePreBlock>{children}</CodePreBlock>,
        }}
      >
        {content}
      </ReactMarkdown>
    </div>
  );
}
