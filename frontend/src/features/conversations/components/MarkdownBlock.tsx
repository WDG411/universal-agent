// 渲染公开正文及引用摘录。内部引用跳转到证据面板，代码块提供复制。

import { isValidElement, useState, type ReactNode } from 'react';  // 使用 React 的状态和生命周期能力。
import { Check, Copy } from 'lucide-react';  // 使用轻量图标表达操作。
import ReactMarkdown from 'react-markdown';  // 把模型正文解析为 React 元素。
import rehypeHighlight from 'rehype-highlight';  // 引入 rehype-highlight 提供的能力。
import remarkGfm from 'remark-gfm';  // 引入 remark-gfm 提供的能力。

import type { KnowledgeSource } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { InlineCitation } from './SourceCitations';  // 引入 ./SourceCitations 提供的能力。

interface MarkdownBlockProps {  // 定义 MarkdownBlockProps 所使用的字段或可选类型。
  content: string;  // 记录面向用户的正文或流片段。
  sources?: ReadonlyMap<string, KnowledgeSource>;  // 提供 sources 的值或类型约束。
  sourceNumbers?: ReadonlyMap<string, number>;  // 提供 sourceNumbers 的值或类型约束。
  kbNameMap?: ReadonlyMap<string, string>;  // 提供 kbNameMap 的值或类型约束。
  onInspectSource?: (parentId: string) => void;  // 将 onInspectSource 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

// 递归提取代码块文本，避免复制高亮产生的标签。
function extractCodeText(node: ReactNode): string {  // 声明 extractCodeText 的调用入口及其输入约定。
  if (typeof node === 'string' || typeof node === 'number') {  // 仅在当前条件满足时执行后续逻辑。
    return String(node);  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。
  if (Array.isArray(node)) {  // 仅在当前条件满足时执行后续逻辑。
    return node.map(extractCodeText).join('');  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。
  if (isValidElement<{ children?: ReactNode }>(node)) {  // 仅在当前条件满足时执行后续逻辑。
    return extractCodeText(node.props.children);  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return '';  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

function CodePreBlock({ children }: { children?: ReactNode }) {  // 声明 CodePreBlock 的调用入口及其输入约定。
  const [copied, setCopied] = useState(false);  // 从 Hook 取得并跟踪 copied。

  let language = 'code';  // 计算或保存 language。
  if (isValidElement<{ className?: string }>(children) && children.props.className) {  // 仅在当前条件满足时执行后续逻辑。
    const match = /language-([\w-]+)/.exec(children.props.className);  // 计算或保存 match。
    if (match?.[1]) {  // 仅在当前条件满足时执行后续逻辑。
      language = match[1];  // 提供 language 的值或类型约束。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  async function handleCopy() {  // 声明 handleCopy 的调用入口及其输入约定。
    const raw = extractCodeText(children).replace(/\n$/, '');  // 计算或保存 raw。
    if (!raw) return;  // 仅在当前条件满足时执行后续逻辑。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      await navigator.clipboard.writeText(raw);  // 等待此异步操作完成再继续。
      setCopied(true);  // 执行 setCopied，更新或消费当前数据。
      window.setTimeout(() => setCopied(false), 1600);  // 执行 window.setTimeout，更新或消费当前数据。
    } catch {  // 补全当前数据结构或表达式的这一项。
      // 非安全上下文或权限受限时静默降级，避免未捕获 Promise 异常
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <div className="group relative my-3 overflow-hidden rounded-xl border border-zinc-800 bg-[#0d1117]">{/* 用容器组织本组内容和布局。 */}
      <div className="flex items-center justify-between border-b border-zinc-800/80 bg-zinc-900/90 px-3.5 py-1.5 text-[11px] text-zinc-400">{/* 用容器组织本组内容和布局。 */}
        <span className="font-mono">{language}</span>{/* 渲染行内文字或图标。 */}
        <button /* 显示可操作按钮。 */
          type="button" /* 设置声明控件语义或载荷类型。 */
          onClick={() => void handleCopy()} /* 设置在用户点击时触发动作。 */
          className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          {copied ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}{/* 将表达式计算的值放入当前界面区域。 */}
          <span>{copied ? '已复制' : '复制'}</span>{/* 渲染行内文字或图标。 */}
        </button>{/* 结束 button 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
      <pre className="!m-0 !rounded-none !border-0 !bg-transparent p-3.5 text-[13px] leading-relaxed">{/* 渲染 pre 组件或元素。 */}
        {children}{/* 将表达式计算的值放入当前界面区域。 */}
      </pre>{/* 结束 pre 对应的界面区域。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 将可见的 Markdown 与当前轮的来源预览接起来。
export function MarkdownBlock({  // 声明 MarkdownBlock 的调用入口及其输入约定。
  content,  // 补全当前数据结构或表达式的这一项。
  sources,  // 补全当前数据结构或表达式的这一项。
  sourceNumbers,  // 补全当前数据结构或表达式的这一项。
  kbNameMap,  // 补全当前数据结构或表达式的这一项。
  onInspectSource,  // 补全当前数据结构或表达式的这一项。
}: MarkdownBlockProps) {  // 补全当前数据结构或表达式的这一项。
  const resolvedNumbers =  // 计算或保存 resolvedNumbers。
    sourceNumbers ?? new Map(Array.from(sources?.keys() ?? [], (id, index) => [id, index + 1]));  // 补全当前数据结构或表达式的这一项。

  return (  // 返回当前状态下的组件内容。
    <div className="markdown-body break-words text-sm text-zinc-900">{/* 用容器组织本组内容和布局。 */}
      <ReactMarkdown /* 渲染 ReactMarkdown 组件或元素。 */
        remarkPlugins={[remarkGfm]} /* 提供 remarkPlugins 的值或类型约束。 */
        rehypePlugins={[rehypeHighlight]} /* 提供 rehypePlugins 的值或类型约束。 */
        components={{  // 提供 components 的值或类型约束。
          a: ({ href, children }) => {  // 提供 a 的值或类型约束。
            if (!href?.startsWith('#source-')) {  // 仅在当前条件满足时执行后续逻辑。
              return (  // 返回当前状态下的组件内容。
                <a href={href} target="_blank" rel="noreferrer">{/* 渲染 a 组件或元素。 */}
                  {children}{/* 将表达式计算的值放入当前界面区域。 */}
                </a>  // 结束 a 对应的界面区域。
              );  // 结束或衔接当前声明、表达式或组件参数。
            }  // 结束或衔接当前声明、表达式或组件参数。
            const id = href.slice('#source-'.length);  // 计算或保存 id。
            const source = sources?.get(id);  // 计算或保存 source。
            const number = resolvedNumbers.get(id);  // 计算或保存 number。
            return source && number != null ? (  // 以当前分支的结果结束本步骤。
              <InlineCitation /* 渲染 InlineCitation 组件或元素。 */
                source={source} /* 提供 source 的值或类型约束。 */
                number={number} /* 提供 number 的值或类型约束。 */
                kbName={kbNameMap?.get(source.kb_id)} /* 提供 kbName 的值或类型约束。 */
                onInspect={onInspectSource} /* 将 onInspect 交给此控件处理交互。 */
              />  // 结束或衔接当前声明、表达式或组件参数。
            ) : null;  // 补全当前数据结构或表达式的这一项。
          },  // 结束或衔接当前声明、表达式或组件参数。
          pre: ({ children }) => <CodePreBlock>{children}</CodePreBlock>,  // 提供 pre 的值或类型约束。
        }} /* 结束或衔接当前声明、表达式或组件参数。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        {content}{/* 将表达式计算的值放入当前界面区域。 */}
      </ReactMarkdown>{/* 结束 ReactMarkdown 对应的界面区域。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
