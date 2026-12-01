// 复用 Radix 弹窗语义和视觉。业务打开状态及完成操作由调用方维护。

import type { ReactNode } from 'react';  // 使用 React 的状态和生命周期能力。
import * as DialogPrimitive from '@radix-ui/react-dialog';  // 借用无障碍控件基元及其交互语义。
import { X } from 'lucide-react';  // 使用轻量图标表达操作。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

export const DialogRoot = DialogPrimitive.Root;  // 补全当前数据结构或表达式的这一项。
export const DialogTrigger = DialogPrimitive.Trigger;  // 补全当前数据结构或表达式的这一项。

interface DialogContentProps {  // 定义 DialogContentProps 所使用的字段或可选类型。
  title: string;  // 记录用于标题或弹窗的简短名称。
  description?: string;  // 记录补充控件或业务信息的说明。
  children: ReactNode;  // 记录组件内部渲染的内容。
  className?: string;  // 记录保持组件基础样式并合并局部样式。
}  // 结束或衔接当前声明、表达式或组件参数。

export function DialogContent({ title, description, children, className }: DialogContentProps) {  // 声明 DialogContent 的调用入口及其输入约定。
  return (  // 返回当前状态下的组件内容。
    <DialogPrimitive.Portal>{/* 渲染 DialogPrimitive.Portal 组件或元素。 */}
      <DialogPrimitive.Overlay className="fixed inset-0 z-50 bg-slate-950/35 backdrop-blur-[3px]" />{/* 渲染 DialogPrimitive.Overlay 组件或元素。 */}
      <DialogPrimitive.Content /* 渲染 DialogPrimitive.Content 组件或元素。 */
        className={cn(  // 设置保持组件基础样式并合并局部样式。
          'fixed top-1/2 left-1/2 z-50 w-full max-w-md -translate-x-1/2 -translate-y-1/2 rounded-2xl border border-slate-200/90 bg-white p-6 shadow-[0_24px_64px_rgba(15,23,42,0.16)] outline-none',  // 使用这段固定文本、标签或类名。
          className,  // 补全当前数据结构或表达式的这一项。
        )} /* 结束或衔接当前声明、表达式或组件参数。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <div className="mb-4 flex items-start justify-between gap-3">{/* 用容器组织本组内容和布局。 */}
          <div>{/* 用容器组织本组内容和布局。 */}
            <DialogPrimitive.Title className="text-base font-semibold tracking-tight text-zinc-950">{/* 渲染 DialogPrimitive.Title 组件或元素。 */}
              {title}{/* 将表达式计算的值放入当前界面区域。 */}
            </DialogPrimitive.Title>{/* 结束 DialogPrimitive.Title 对应的界面区域。 */}
            {description && (  // 补全当前数据结构或表达式的这一项。
              <DialogPrimitive.Description className="mt-1 text-xs leading-relaxed text-zinc-500">{/* 渲染 DialogPrimitive.Description 组件或元素。 */}
                {description}{/* 将表达式计算的值放入当前界面区域。 */}
              </DialogPrimitive.Description>  // 结束 DialogPrimitive.Description 对应的界面区域。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
          <DialogPrimitive.Close /* 渲染 DialogPrimitive.Close 组件或元素。 */
            aria-label="关闭弹窗" /* 设置向辅助技术提供控件的可读名称。 */
            className="rounded-lg p-1 text-zinc-400 transition-colors hover:bg-zinc-100 hover:text-zinc-800 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <X className="h-4 w-4" />{/* 渲染 X 组件或元素。 */}
          </DialogPrimitive.Close>{/* 结束 DialogPrimitive.Close 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        {children}{/* 将表达式计算的值放入当前界面区域。 */}
      </DialogPrimitive.Content>{/* 结束 DialogPrimitive.Content 对应的界面区域。 */}
    </DialogPrimitive.Portal>  // 结束 DialogPrimitive.Portal 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
