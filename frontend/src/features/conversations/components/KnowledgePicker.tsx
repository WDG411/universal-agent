// 展示当前用户可调用的知识库。切换挂载会改变下一条消息的检索范围。

import { useState } from 'react';  // 使用 React 的状态和生命周期能力。
import * as Popover from '@radix-ui/react-popover';  // 借用无障碍控件基元及其交互语义。
import { ArrowUpRight, BookOpen, Check, Layers } from 'lucide-react';  // 使用轻量图标表达操作。
import { motion } from 'motion/react';  // 为界面状态转换提供动画。
import type { KnowledgeBaseItem } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

interface KnowledgePickerProps {  // 定义 KnowledgePickerProps 所使用的字段或可选类型。
  knowledgeBases: KnowledgeBaseItem[];  // 提供 knowledgeBases 的值或类型约束。
  selectedKbIds: string[];  // 提供 selectedKbIds 的值或类型约束。
  disabled?: boolean;  // 记录当前是否禁止交互。
  onToggleKb: (kbId: string) => void;  // 将 onToggleKb 交给此控件处理交互。
  onOpenWorkspace: () => void;  // 将 onOpenWorkspace 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

export function KnowledgePicker({  // 声明 KnowledgePicker 的调用入口及其输入约定。
  knowledgeBases = [],  // 提供 knowledgeBases 的值或类型约束。
  selectedKbIds = [],  // 提供 selectedKbIds 的值或类型约束。
  disabled,  // 补全当前数据结构或表达式的这一项。
  onToggleKb,  // 补全当前数据结构或表达式的这一项。
  onOpenWorkspace,  // 补全当前数据结构或表达式的这一项。
}: KnowledgePickerProps) {  // 补全当前数据结构或表达式的这一项。
  const [open, setOpen] = useState(false);  // 从 Hook 取得并跟踪 open。
  const count = selectedKbIds.length;  // 计算或保存 count。

  return (  // 返回当前状态下的组件内容。
    <Popover.Root open={open} onOpenChange={setOpen}>{/* 渲染 Popover.Root 组件或元素。 */}
      <Popover.Trigger asChild>{/* 渲染 Popover.Trigger 组件或元素。 */}
        <button /* 显示可操作按钮。 */
          type="button" /* 设置声明控件语义或载荷类型。 */
          disabled={disabled} /* 设置当前是否禁止交互。 */
          title="知识库"
          aria-label={count > 0 ? `知识库（已选 ${count} 个）` : '知识库'}
          className={cn(  // 设置保持组件基础样式并合并局部样式。
            'relative inline-flex size-8 shrink-0 items-center justify-center rounded-lg border text-xs font-medium transition-all cursor-pointer disabled:cursor-not-allowed disabled:opacity-50 sm:w-auto sm:gap-1.5 sm:px-2.5',
            count > 0  // 补全当前数据结构或表达式的这一项。
              ? 'border-emerald-200 bg-emerald-50/80 text-emerald-800 hover:bg-emerald-100/70'  // 补全当前数据结构或表达式的这一项。
              : 'border-transparent bg-transparent text-zinc-600 hover:bg-zinc-100 hover:text-zinc-900 sm:border-zinc-200/80 sm:bg-zinc-50/70 sm:hover:border-zinc-300',
          )} /* 结束或衔接当前声明、表达式或组件参数。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <BookOpen className={cn('size-4 sm:size-3.5', count > 0 ? 'text-emerald-600' : 'text-zinc-500')} />{/* 渲染 BookOpen 组件或元素。 */}
          <span className="hidden sm:inline">知识库</span>{/* 移动端隐藏文字，仅保留图标。 */}
          {count > 0 && (  // 补全当前数据结构或表达式的这一项。
            <span className="absolute -top-1 -right-1 flex size-4 items-center justify-center rounded-full bg-emerald-600 text-[10px] font-semibold text-white sm:static sm:size-auto sm:px-1.5 sm:py-0.2">{/* 渲染行内文字或图标。 */}
              {count}{/* 将表达式计算的值放入当前界面区域。 */}
            </span>  // 结束 span 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </button>{/* 结束 button 对应的界面区域。 */}
      </Popover.Trigger>{/* 结束 Popover.Trigger 对应的界面区域。 */}

      <Popover.Portal>{/* 渲染 Popover.Portal 组件或元素。 */}
        <Popover.Content align="start" side="top" sideOffset={8} className="z-50 outline-none">{/* 渲染 Popover.Content 组件或元素。 */}
          <motion.div /* 渲染 motion.div 组件或元素。 */
            initial={{ opacity: 0, y: 4, scale: 0.98 }} /* 提供 initial 的值或类型约束。 */
            animate={{ opacity: 1, y: 0, scale: 1 }} /* 提供 animate 的值或类型约束。 */
            transition={{ duration: 0.14 }} /* 提供 transition 的值或类型约束。 */
            className="w-76 max-w-[calc(100vw-1.5rem)] overflow-hidden rounded-2xl border border-zinc-200/90 bg-white p-1.5 shadow-[0_12px_36px_rgba(0,0,0,0.1)]" /* 设置保持组件基础样式并合并局部样式。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <div className="flex items-center justify-between px-2.5 py-1.5">{/* 用容器组织本组内容和布局。 */}
              <span className="text-[11px] font-medium text-zinc-500">挂载对话检索知识库</span>{/* 渲染行内文字或图标。 */}
              <button /* 显示可操作按钮。 */
                type="button" /* 设置声明控件语义或载荷类型。 */
                onClick={() => {  // 设置在用户点击时触发动作。
                  setOpen(false);  // 执行 setOpen，更新或消费当前数据。
                  onOpenWorkspace();  // 执行 onOpenWorkspace，更新或消费当前数据。
                }} /* 结束或衔接当前声明、表达式或组件参数。 */
                className="inline-flex items-center gap-0.5 text-[11px] font-medium text-indigo-600 hover:text-indigo-700 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <span>管理文档</span>{/* 渲染行内文字或图标。 */}
                <ArrowUpRight className="h-3 w-3" />{/* 渲染 ArrowUpRight 组件或元素。 */}
              </button>{/* 结束 button 对应的界面区域。 */}
            </div>{/* 结束 div 对应的界面区域。 */}

            {knowledgeBases.length === 0 ? (  // 补全当前数据结构或表达式的这一项。
              <div className="px-3 py-6 text-center text-xs text-zinc-400">{/* 用容器组织本组内容和布局。 */}
                暂无知识库，点击右上角前往创建{/* 呈现当前控件的可见文本或子项。 */}
              </div>  // 结束 div 对应的界面区域。
            ) : (  // 补全当前数据结构或表达式的这一项。
              <div className="max-h-60 space-y-0.5 overflow-y-auto">{/* 用容器组织本组内容和布局。 */}
                {knowledgeBases.map((kb) => {  // 补全当前数据结构或表达式的这一项。
                  const active = selectedKbIds.includes(kb.kb_id);  // 计算或保存 active。
                  return (  // 返回当前状态下的组件内容。
                    <button /* 显示可操作按钮。 */
                      key={kb.kb_id} /* 设置保持列表项在刷新和排序后的身份。 */
                      type="button" /* 设置声明控件语义或载荷类型。 */
                      onClick={() => onToggleKb(kb.kb_id)} /* 设置在用户点击时触发动作。 */
                      className={cn(  // 设置保持组件基础样式并合并局部样式。
                        'flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors cursor-pointer',  // 使用这段固定文本、标签或类名。
                        active ? 'bg-emerald-50/70' : 'hover:bg-zinc-50',  // 补全当前数据结构或表达式的这一项。
                      )} /* 结束或衔接当前声明、表达式或组件参数。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <div /* 用容器组织本组内容和布局。 */
                        className={cn(  // 设置保持组件基础样式并合并局部样式。
                          'mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-[5px] border transition-colors',  // 使用这段固定文本、标签或类名。
                          active  // 补全当前数据结构或表达式的这一项。
                            ? 'border-emerald-600 bg-emerald-600 text-white'  // 补全当前数据结构或表达式的这一项。
                            : 'border-zinc-300 bg-white',  // 补全当前数据结构或表达式的这一项。
                        )} /* 结束或衔接当前声明、表达式或组件参数。 */
                      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        {active && <Check className="h-3 w-3 stroke-[2.5]" />}{/* 仅在相应状态成立时显示这部分内容。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                      <div className="min-w-0 flex-1">{/* 用容器组织本组内容和布局。 */}
                        <div className="truncate text-xs font-semibold text-zinc-900">{kb.name}</div>{/* 用容器组织本组内容和布局。 */}
                        <div className="mt-0.5 flex items-center gap-2 text-[11px] text-zinc-500">{/* 用容器组织本组内容和布局。 */}
                          <span className="inline-flex items-center gap-1">{/* 渲染行内文字或图标。 */}
                            <Layers className="h-3 w-3 text-zinc-400" />{/* 渲染 Layers 组件或元素。 */}
                            {(kb.documents ?? []).length} 篇文档{/* 将表达式计算的值放入当前界面区域。 */}
                          </span>{/* 结束 span 对应的界面区域。 */}
                          <span>·</span>{/* 渲染行内文字或图标。 */}
                          <span>{kb.config.hybrid_bm25 ? '混合检索' : '稠密向量'}</span>{/* 渲染行内文字或图标。 */}
                        </div>{/* 结束 div 对应的界面区域。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                    </button>  // 结束 button 对应的界面区域。
                  );  // 结束或衔接当前声明、表达式或组件参数。
                })}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </div>  // 结束 div 对应的界面区域。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </motion.div>{/* 结束 motion.div 对应的界面区域。 */}
        </Popover.Content>{/* 结束 Popover.Content 对应的界面区域。 */}
      </Popover.Portal>{/* 结束 Popover.Portal 对应的界面区域。 */}
    </Popover.Root>  // 结束 Popover.Root 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
