// 呈现编号引用、来源标题与章节路径，并在详细面板展示保存的证据。

import { Fragment, useState } from 'react';  // 使用 React 的状态和生命周期能力。
import * as DialogPrimitive from '@radix-ui/react-dialog';  // 借用无障碍控件基元及其交互语义。
import * as Popover from '@radix-ui/react-popover';  // 借用无障碍控件基元及其交互语义。
import {  // 导入下方列出的共享依赖。
  Check,  // 补全当前数据结构或表达式的这一项。
  ChevronLeft,  // 补全当前数据结构或表达式的这一项。
  ChevronRight,  // 补全当前数据结构或表达式的这一项。
  Copy,  // 补全当前数据结构或表达式的这一项。
  FileText,  // 补全当前数据结构或表达式的这一项。
  Maximize2,  // 补全当前数据结构或表达式的这一项。
  X,  // 补全当前数据结构或表达式的这一项。
} from 'lucide-react';  // 使用这段固定文本、标签或类名。
import { motion } from 'motion/react';  // 为界面状态转换提供动画。
import ReactMarkdown from 'react-markdown';  // 把模型正文解析为 React 元素。
import rehypeHighlight from 'rehype-highlight';  // 引入 rehype-highlight 提供的能力。
import remarkGfm from 'remark-gfm';  // 引入 remark-gfm 提供的能力。
import type { KnowledgeSource } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。
import type { OrderedCitation } from '../citations';  // 引入 ../citations 提供的能力。

function CopyTextButton({  // 声明 CopyTextButton 的调用入口及其输入约定。
  text,  // 补全当前数据结构或表达式的这一项。
  label = '复制片段',  // 提供 label 的值或类型约束。
}: {  // 补全当前数据结构或表达式的这一项。
  text: string;  // 提供 text 的值或类型约束。
  label?: string;  // 提供 label 的值或类型约束。
}) {  // 补全当前数据结构或表达式的这一项。
  const [copied, setCopied] = useState(false);  // 从 Hook 取得并跟踪 copied。

  async function handleCopy() {  // 声明 handleCopy 的调用入口及其输入约定。
    if (!text) return;  // 仅在当前条件满足时执行后续逻辑。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      await navigator.clipboard.writeText(text);  // 等待此异步操作完成再继续。
      setCopied(true);  // 执行 setCopied，更新或消费当前数据。
      window.setTimeout(() => setCopied(false), 1600);  // 执行 window.setTimeout，更新或消费当前数据。
    } catch {  // 补全当前数据结构或表达式的这一项。
      // 非安全上下文或权限受限时静默降级
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <button /* 显示可操作按钮。 */
      type="button" /* 设置声明控件语义或载荷类型。 */
      onClick={() => void handleCopy()} /* 设置在用户点击时触发动作。 */
      className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium text-zinc-600 transition-colors hover:bg-zinc-200/70 hover:text-zinc-900 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      {copied ? (  // 补全当前数据结构或表达式的这一项。
        <Check className="h-3 w-3 text-emerald-600" />  // 渲染 Check 组件或元素。
      ) : (  // 补全当前数据结构或表达式的这一项。
        <Copy className="h-3 w-3" />  // 渲染 Copy 组件或元素。
      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
      <span>{copied ? '已复制' : label}</span>{/* 渲染行内文字或图标。 */}
    </button>  // 结束 button 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

function SectionBreadcrumbs({  // 声明 SectionBreadcrumbs 的调用入口及其输入约定。
  sectionPath,  // 补全当前数据结构或表达式的这一项。
  className,  // 补全当前数据结构或表达式的这一项。
}: {  // 补全当前数据结构或表达式的这一项。
  sectionPath: string[];  // 提供 sectionPath 的值或类型约束。
  className?: string;  // 记录保持组件基础样式并合并局部样式。
}) {  // 补全当前数据结构或表达式的这一项。
  if (sectionPath.length === 0) return null;  // 仅在当前条件满足时执行后续逻辑。
  return (  // 返回当前状态下的组件内容。
    <div className={cn('flex flex-wrap items-center gap-1 text-[11px] text-zinc-500', className)}>{/* 用容器组织本组内容和布局。 */}
      {sectionPath.map((segment, idx) => (  // 补全当前数据结构或表达式的这一项。
        <Fragment key={`${idx}-${segment}`}>{/* 渲染 Fragment 组件或元素。 */}
          {idx > 0 && <ChevronRight aria-hidden="true" className="h-3 w-3 shrink-0 text-zinc-300" />}{/* 仅在相应状态成立时显示这部分内容。 */}
          <span className="break-words">{segment}</span>{/* 渲染行内文字或图标。 */}
        </Fragment>  // 结束 Fragment 对应的界面区域。
      ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

interface InlineCitationProps {  // 定义 InlineCitationProps 所使用的字段或可选类型。
  source: KnowledgeSource;  // 提供 source 的值或类型约束。
  number: number;  // 提供 number 的值或类型约束。
  kbName?: string;  // 提供 kbName 的值或类型约束。
  onInspect?: (parentId: string) => void;  // 将 onInspect 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

// 在正文邻近位置呈现编号与简短来源，不必将完整证据嵌入回答。
export function InlineCitation({  // 声明 InlineCitation 的调用入口及其输入约定。
  source,  // 补全当前数据结构或表达式的这一项。
  number,  // 补全当前数据结构或表达式的这一项。
  kbName,  // 补全当前数据结构或表达式的这一项。
  onInspect,  // 补全当前数据结构或表达式的这一项。
}: InlineCitationProps) {  // 补全当前数据结构或表达式的这一项。
  const [open, setOpen] = useState(false);  // 从 Hook 取得并跟踪 open。
  const sectionText = source.section_path.join(' › ');  // 计算或保存 sectionText。
  const tooltip = sectionText  // 计算或保存 tooltip。
    ? `[${number}] ${source.file_name} · ${sectionText}`  // 补全当前数据结构或表达式的这一项。
    : `[${number}] ${source.file_name}`;  // 补全当前数据结构或表达式的这一项。

  return (  // 返回当前状态下的组件内容。
    <Popover.Root open={open} onOpenChange={setOpen}>{/* 渲染 Popover.Root 组件或元素。 */}
      <Popover.Trigger asChild>{/* 渲染 Popover.Trigger 组件或元素。 */}
        <button /* 显示可操作按钮。 */
          type="button" /* 设置声明控件语义或载荷类型。 */
          title={tooltip} /* 设置用于标题或弹窗的简短名称。 */
          aria-label={`查看来源 ${number}：${source.file_name}`} /* 设置向辅助技术提供控件的可读名称。 */
          className={cn(  // 设置保持组件基础样式并合并局部样式。
            'mx-0.5 inline-flex h-[1.15rem] min-w-[1.15rem] -translate-y-[0.08em] cursor-pointer items-center justify-center rounded-md px-1.5 align-middle font-mono text-[10px] font-semibold leading-none transition-all',  // 使用这段固定文本、标签或类名。
            'bg-indigo-50 text-indigo-700 ring-1 ring-inset ring-indigo-200/90',  // 使用这段固定文本、标签或类名。
            'hover:bg-indigo-600 hover:text-white hover:ring-indigo-600',  // 提供 hover 的值或类型约束。
            'data-[state=open]:bg-indigo-600 data-[state=open]:text-white data-[state=open]:ring-indigo-600',  // 使用这段固定文本、标签或类名。
            'focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-indigo-500',  // 提供 focus-visible 的值或类型约束。
          )} /* 结束或衔接当前声明、表达式或组件参数。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          {number}{/* 将表达式计算的值放入当前界面区域。 */}
        </button>{/* 结束 button 对应的界面区域。 */}
      </Popover.Trigger>{/* 结束 Popover.Trigger 对应的界面区域。 */}
      <Popover.Portal>{/* 渲染 Popover.Portal 组件或元素。 */}
        <Popover.Content /* 渲染 Popover.Content 组件或元素。 */
          aria-label={`来源 ${number} 预览`} /* 设置向辅助技术提供控件的可读名称。 */
          side="top" /* 提供 side 的值或类型约束。 */
          align="start" /* 提供 align 的值或类型约束。 */
          sideOffset={8} /* 提供 sideOffset 的值或类型约束。 */
          collisionPadding={12} /* 提供 collisionPadding 的值或类型约束。 */
          className="z-50 outline-none" /* 设置保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <motion.div /* 渲染 motion.div 组件或元素。 */
            initial={{ opacity: 0, y: 4, scale: 0.98 }} /* 提供 initial 的值或类型约束。 */
            animate={{ opacity: 1, y: 0, scale: 1 }} /* 提供 animate 的值或类型约束。 */
            transition={{ duration: 0.14 }} /* 提供 transition 的值或类型约束。 */
            className="w-[min(27rem,calc(100vw-24px))] overflow-hidden rounded-2xl border border-zinc-200/90 bg-white text-zinc-900 shadow-[0_16px_42px_rgba(0,0,0,0.12)]" /* 设置保持组件基础样式并合并局部样式。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <div className="flex items-start gap-2.5 border-b border-zinc-100 bg-zinc-50/70 px-3.5 py-2.5">{/* 用容器组织本组内容和布局。 */}
              <span className="mt-0.5 inline-flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md bg-indigo-600 px-1.5 font-mono text-[10px] font-semibold text-white">{/* 渲染行内文字或图标。 */}
                {number}{/* 将表达式计算的值放入当前界面区域。 */}
              </span>{/* 结束 span 对应的界面区域。 */}
              <div className="min-w-0 flex-1">{/* 用容器组织本组内容和布局。 */}
                <div className="flex items-center gap-1.5">{/* 用容器组织本组内容和布局。 */}
                  <FileText aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-zinc-400" />{/* 渲染 FileText 组件或元素。 */}
                  <p /* 呈现说明或提示文本。 */
                    title={source.file_name} /* 设置用于标题或弹窗的简短名称。 */
                    className="truncate text-xs font-semibold leading-5 text-zinc-900" /* 设置保持组件基础样式并合并局部样式。 */
                  >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    {source.file_name}{/* 将表达式计算的值放入当前界面区域。 */}
                  </p>{/* 结束 p 对应的界面区域。 */}
                  {kbName && (  // 补全当前数据结构或表达式的这一项。
                    <span className="shrink-0 rounded-md bg-zinc-200/70 px-1.5 py-0.5 text-[10px] font-medium text-zinc-600">{/* 渲染行内文字或图标。 */}
                      {kbName}{/* 将表达式计算的值放入当前界面区域。 */}
                    </span>  // 结束 span 对应的界面区域。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
                <SectionBreadcrumbs sectionPath={source.section_path} className="mt-0.5" />{/* 渲染 SectionBreadcrumbs 组件或元素。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
              <Popover.Close /* 渲染 Popover.Close 组件或元素。 */
                aria-label="关闭来源预览" /* 设置向辅助技术提供控件的可读名称。 */
                className="rounded-lg p-1 text-zinc-400 transition-colors hover:bg-zinc-200/70 hover:text-zinc-800 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <X className="h-3.5 w-3.5" />{/* 渲染 X 组件或元素。 */}
              </Popover.Close>{/* 结束 Popover.Close 对应的界面区域。 */}
            </div>{/* 结束 div 对应的界面区域。 */}

            <div className="max-h-60 overflow-y-auto px-3.5 py-3">{/* 用容器组织本组内容和布局。 */}
              <div className="markdown-citation break-words">{/* 用容器组织本组内容和布局。 */}
                <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeHighlight]}>{/* 渲染 ReactMarkdown 组件或元素。 */}
                  {source.content}{/* 将表达式计算的值放入当前界面区域。 */}
                </ReactMarkdown>{/* 结束 ReactMarkdown 对应的界面区域。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
            </div>{/* 结束 div 对应的界面区域。 */}

            <div className="flex items-center justify-between border-t border-zinc-100 bg-zinc-50/60 px-2.5 py-1.5">{/* 用容器组织本组内容和布局。 */}
              <CopyTextButton key={source.parent_id} text={source.content} />{/* 渲染 CopyTextButton 组件或元素。 */}
              {onInspect && (  // 补全当前数据结构或表达式的这一项。
                <button /* 显示可操作按钮。 */
                  type="button" /* 设置声明控件语义或载荷类型。 */
                  onClick={() => {  // 设置在用户点击时触发动作。
                    setOpen(false);  // 执行 setOpen，更新或消费当前数据。
                    onInspect(source.parent_id);  // 执行 onInspect，更新或消费当前数据。
                  }} /* 结束或衔接当前声明、表达式或组件参数。 */
                  className="inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium text-indigo-600 transition-colors hover:bg-indigo-50 hover:text-indigo-700 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <Maximize2 className="h-3 w-3" />{/* 渲染 Maximize2 组件或元素。 */}
                  <span>查看全文</span>{/* 渲染行内文字或图标。 */}
                </button>  // 结束 button 对应的界面区域。
              )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
            </div>{/* 结束 div 对应的界面区域。 */}
          </motion.div>{/* 结束 motion.div 对应的界面区域。 */}
        </Popover.Content>{/* 结束 Popover.Content 对应的界面区域。 */}
      </Popover.Portal>{/* 结束 Popover.Portal 对应的界面区域。 */}
    </Popover.Root>  // 结束 Popover.Root 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

interface SourceDetailDialogProps {  // 定义 SourceDetailDialogProps 所使用的字段或可选类型。
  items: OrderedCitation[];  // 提供 items 的值或类型约束。
  activeId: string | null;  // 提供 activeId 的值或类型约束。
  onSelectId: (parentId: string) => void;  // 将 onSelectId 交给此控件处理交互。
  onClose: () => void;  // 将 onClose 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

// 允许同一轮的多个引用共用详情区域，内容来自检索时保存的快照。
export function SourceDetailDialog({  // 声明 SourceDetailDialog 的调用入口及其输入约定。
  items,  // 补全当前数据结构或表达式的这一项。
  activeId,  // 补全当前数据结构或表达式的这一项。
  onSelectId,  // 补全当前数据结构或表达式的这一项。
  onClose,  // 补全当前数据结构或表达式的这一项。
}: SourceDetailDialogProps) {  // 补全当前数据结构或表达式的这一项。
  const activeIndex = activeId ? items.findIndex((item) => item.source.parent_id === activeId) : -1;  // 计算或保存 activeIndex。
  const activeItem = activeIndex >= 0 ? items[activeIndex] : null;  // 计算或保存 activeItem。

  return (  // 返回当前状态下的组件内容。
    <DialogPrimitive.Root open={activeItem !== null} onOpenChange={(open) => !open && onClose()}>{/* 渲染 DialogPrimitive.Root 组件或元素。 */}
      <DialogPrimitive.Portal>{/* 渲染 DialogPrimitive.Portal 组件或元素。 */}
        <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-black/35 backdrop-blur-[2px]" />{/* 渲染 DialogPrimitive.Overlay 组件或元素。 */}
        <DialogPrimitive.Content className="fixed top-1/2 left-1/2 z-50 flex max-h-[82vh] w-[min(44rem,calc(100vw-24px))] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-2xl border border-zinc-200 bg-white shadow-[0_24px_64px_rgba(0,0,0,0.16)] outline-none">{/* 渲染 DialogPrimitive.Content 组件或元素。 */}
          {activeItem && (  // 补全当前数据结构或表达式的这一项。
            <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
              <div className="flex items-start justify-between gap-3 border-b border-zinc-100 bg-zinc-50/70 px-5 py-4">{/* 用容器组织本组内容和布局。 */}
                <div className="min-w-0 flex-1">{/* 用容器组织本组内容和布局。 */}
                  <div className="flex flex-wrap items-center gap-2">{/* 用容器组织本组内容和布局。 */}
                    <span /* 渲染行内文字或图标。 */
                      className={cn(  // 设置保持组件基础样式并合并局部样式。
                        'inline-flex h-5 min-w-5 items-center justify-center rounded-md px-1.5 font-mono text-[11px] font-semibold',  // 使用这段固定文本、标签或类名。
                        activeItem.cited  // 补全当前数据结构或表达式的这一项。
                          ? 'bg-indigo-600 text-white'  // 补全当前数据结构或表达式的这一项。
                          : 'bg-zinc-200 text-zinc-700',  // 补全当前数据结构或表达式的这一项。
                      )} /* 结束或衔接当前声明、表达式或组件参数。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      {activeItem.number}{/* 将表达式计算的值放入当前界面区域。 */}
                    </span>{/* 结束 span 对应的界面区域。 */}
                    <span className="rounded-md bg-zinc-200/70 px-1.5 py-0.5 text-[10px] font-medium text-zinc-600">{/* 渲染行内文字或图标。 */}
                      {activeItem.cited ? '正文引用' : '检索参考'}{/* 将表达式计算的值放入当前界面区域。 */}
                    </span>{/* 结束 span 对应的界面区域。 */}
                    {activeItem.kbName && (  // 补全当前数据结构或表达式的这一项。
                      <span className="rounded-md bg-emerald-50 px-1.5 py-0.5 text-[10px] font-medium text-emerald-700 ring-1 ring-inset ring-emerald-200/70">{/* 渲染行内文字或图标。 */}
                        {activeItem.kbName}{/* 将表达式计算的值放入当前界面区域。 */}
                      </span>  // 结束 span 对应的界面区域。
                    )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}

                  <DialogPrimitive.Title className="mt-2 break-words text-sm font-semibold tracking-tight text-zinc-950">{/* 渲染 DialogPrimitive.Title 组件或元素。 */}
                    {activeItem.source.file_name}{/* 将表达式计算的值放入当前界面区域。 */}
                  </DialogPrimitive.Title>{/* 结束 DialogPrimitive.Title 对应的界面区域。 */}
                  <DialogPrimitive.Description asChild>{/* 渲染 DialogPrimitive.Description 组件或元素。 */}
                    <div>{/* 用容器组织本组内容和布局。 */}
                      <SectionBreadcrumbs /* 渲染 SectionBreadcrumbs 组件或元素。 */
                        sectionPath={activeItem.source.section_path} /* 提供 sectionPath 的值或类型约束。 */
                        className="mt-1" /* 设置保持组件基础样式并合并局部样式。 */
                      />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}
                  </DialogPrimitive.Description>{/* 结束 DialogPrimitive.Description 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}

                <DialogPrimitive.Close /* 渲染 DialogPrimitive.Close 组件或元素。 */
                  aria-label="关闭来源详情" /* 设置向辅助技术提供控件的可读名称。 */
                  className="rounded-lg p-1.5 text-zinc-400 transition-colors hover:bg-zinc-200/70 hover:text-zinc-900 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <X className="h-4 w-4" />{/* 渲染 X 组件或元素。 */}
                </DialogPrimitive.Close>{/* 结束 DialogPrimitive.Close 对应的界面区域。 */}
              </div>{/* 结束 div 对应的界面区域。 */}

              <div className="flex-1 overflow-y-auto px-6 py-4">{/* 用容器组织本组内容和布局。 */}
                <div className="markdown-citation break-words">{/* 用容器组织本组内容和布局。 */}
                  <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeHighlight]}>{/* 渲染 ReactMarkdown 组件或元素。 */}
                    {activeItem.source.content}{/* 将表达式计算的值放入当前界面区域。 */}
                  </ReactMarkdown>{/* 结束 ReactMarkdown 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
              </div>{/* 结束 div 对应的界面区域。 */}

              <div className="flex items-center justify-between border-t border-zinc-100 bg-zinc-50/70 px-4 py-2.5">{/* 用容器组织本组内容和布局。 */}
                <div className="flex items-center gap-3">{/* 用容器组织本组内容和布局。 */}
                  <CopyTextButton /* 渲染 CopyTextButton 组件或元素。 */
                    key={activeItem.source.parent_id} /* 设置保持列表项在刷新和排序后的身份。 */
                    text={activeItem.source.content} /* 提供 text 的值或类型约束。 */
                    label="复制原文" /* 提供 label 的值或类型约束。 */
                  />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <span className="text-[11px] text-zinc-400">{/* 渲染行内文字或图标。 */}
                    {activeItem.source.content.length} 字{/* 将表达式计算的值放入当前界面区域。 */}
                  </span>{/* 结束 span 对应的界面区域。 */}
                </div>{/* 结束 div 对应的界面区域。 */}

                {items.length > 1 && (  // 补全当前数据结构或表达式的这一项。
                  <div className="flex items-center gap-1.5">{/* 用容器组织本组内容和布局。 */}
                    <button /* 显示可操作按钮。 */
                      type="button" /* 设置声明控件语义或载荷类型。 */
                      disabled={activeIndex <= 0} /* 设置当前是否禁止交互。 */
                      onClick={() => {  // 设置在用户点击时触发动作。
                        const prev = items[activeIndex - 1];  // 计算或保存 prev。
                        if (prev) onSelectId(prev.source.parent_id);  // 仅在当前条件满足时执行后续逻辑。
                      }} /* 结束或衔接当前声明、表达式或组件参数。 */
                      className="inline-flex h-7 items-center gap-0.5 rounded-lg border border-zinc-200 bg-white px-2 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-40 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <ChevronLeft className="h-3.5 w-3.5" />{/* 渲染 ChevronLeft 组件或元素。 */}
                      <span>上一条</span>{/* 渲染行内文字或图标。 */}
                    </button>{/* 结束 button 对应的界面区域。 */}
                    <span className="min-w-10 text-center font-mono text-[11px] text-zinc-500">{/* 渲染行内文字或图标。 */}
                      {activeIndex + 1} / {items.length}{/* 将表达式计算的值放入当前界面区域。 */}
                    </span>{/* 结束 span 对应的界面区域。 */}
                    <button /* 显示可操作按钮。 */
                      type="button" /* 设置声明控件语义或载荷类型。 */
                      disabled={activeIndex >= items.length - 1} /* 设置当前是否禁止交互。 */
                      onClick={() => {  // 设置在用户点击时触发动作。
                        const next = items[activeIndex + 1];  // 计算或保存 next。
                        if (next) onSelectId(next.source.parent_id);  // 仅在当前条件满足时执行后续逻辑。
                      }} /* 结束或衔接当前声明、表达式或组件参数。 */
                      className="inline-flex h-7 items-center gap-0.5 rounded-lg border border-zinc-200 bg-white px-2 text-xs font-medium text-zinc-700 transition-colors hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-40 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <span>下一条</span>{/* 渲染行内文字或图标。 */}
                      <ChevronRight className="h-3.5 w-3.5" />{/* 渲染 ChevronRight 组件或元素。 */}
                    </button>{/* 结束 button 对应的界面区域。 */}
                  </div>  // 结束 div 对应的界面区域。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
            </>  // 结束当前 JSX 片段。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </DialogPrimitive.Content>{/* 结束 DialogPrimitive.Content 对应的界面区域。 */}
      </DialogPrimitive.Portal>{/* 结束 DialogPrimitive.Portal 对应的界面区域。 */}
    </DialogPrimitive.Root>  // 结束 DialogPrimitive.Root 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
