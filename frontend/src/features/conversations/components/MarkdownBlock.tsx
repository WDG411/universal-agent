// 渲染公开正文及引用摘录。内部引用跳转到证据面板，代码块提供复制；
// 按顶层 Markdown 块（尊重围栏代码块边界）切分并对历史完成块做 memo，流式输出仅重渲尾部活动块。

import { isValidElement, memo, useMemo, type ReactNode } from 'react';
import { Check, Copy } from 'lucide-react';
import ReactMarkdown, { type Components } from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';

import type { KnowledgeSource } from '@/protocol/events';
import { useClipboardCopy } from '@/shared/hooks/useClipboardCopy';
import { splitMarkdownBlocks } from './markdownBlocks';
import { InlineCitation } from './SourceCitations';

const REMARK_PLUGINS = [remarkGfm];
const REHYPE_PLUGINS = [rehypeHighlight];

const MarkdownSegment = memo(function MarkdownSegment({
  block,
  components,
}: {
  block: string;
  components: Components;
}) {
  return (
    <ReactMarkdown
      remarkPlugins={REMARK_PLUGINS}
      rehypePlugins={REHYPE_PLUGINS}
      components={components}
    >
      {block}
    </ReactMarkdown>
  );
});

interface MarkdownBlockProps {
  content: string;
  sources?: ReadonlyMap<string, KnowledgeSource>;
  sourceNumbers?: ReadonlyMap<string, number>;
  kbNameMap?: ReadonlyMap<string, string>;
  onInspectSource?: (parentId: string) => void;
}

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
  const { copied, copy } = useClipboardCopy(1600);

  let language = 'code';
  if (isValidElement<{ className?: string }>(children) && children.props.className) {
    const match = /language-([\w-]+)/.exec(children.props.className);
    if (match?.[1]) {
      language = match[1];
    }
  }

  function handleCopy() {
    const raw = extractCodeText(children).replace(/\n$/, '');
    if (!raw) return;
    void copy(raw);
  }

  return (
    <div className="group relative my-3 overflow-hidden rounded-xl border border-outline-variant bg-[#1b1a17]">
      <div className="flex items-center justify-between border-b border-[#3a3832] bg-[#252420] px-3.5 py-1.5 text-[11px] text-[#b5b0a6]">
        <span className="font-mono">{language}</span>
        <button
          type="button"
          onClick={handleCopy}
          className="inline-flex cursor-pointer items-center gap-1 rounded-md px-1.5 py-0.5 text-[#b5b0a6] transition-colors hover:bg-[#33312c] hover:text-[#ece8df]"
        >
          {copied ? <Check className="h-3 w-3 text-[#e27d5e]" /> : <Copy className="h-3 w-3" />}
          <span>{copied ? '已复制' : '复制'}</span>
        </button>
      </div>
      <pre className="!m-0 !rounded-none !border-0 !bg-transparent p-3.5 text-[13px] leading-relaxed">
        {children}
      </pre>
    </div>
  );
}

export function MarkdownBlock({
  content,
  sources,
  sourceNumbers,
  kbNameMap,
  onInspectSource,
}: MarkdownBlockProps) {
  const resolvedNumbers = useMemo(
    () => sourceNumbers ?? new Map(Array.from(sources?.keys() ?? [], (id, index) => [id, index + 1])),
    [sourceNumbers, sources],
  );

  const components = useMemo<Components>(() => ({
    a: ({ href, children }) => {
      if (!href?.startsWith('#source-')) {
        return (
          <a href={href} target="_blank" rel="noopener noreferrer">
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
    pre: CodePreBlock,
  }), [kbNameMap, onInspectSource, resolvedNumbers, sources]);

  const blocks = useMemo(() => splitMarkdownBlocks(content), [content]);

  return (
    <div className="markdown-body break-words text-sm text-on-surface">
      {blocks.map((block, index) => (
        <MarkdownSegment key={index} block={block} components={components} />
      ))}
    </div>
  );
}
