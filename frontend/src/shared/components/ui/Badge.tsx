// 短状态标签的基础样式。语义由业务模块转换成对应色调。

import type { HTMLAttributes } from 'react';  // 使用 React 的状态和生命周期能力。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

type BadgeTone = 'neutral' | 'blue' | 'green' | 'amber' | 'red';  // 声明 BadgeTone 的调用入口及其输入约定。

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {  // 定义 BadgeProps 所使用的字段或可选类型。
  tone?: BadgeTone;  // 提供 tone 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

const toneClasses: Record<BadgeTone, string> = {  // 计算或保存 toneClasses。
  neutral: 'bg-zinc-100 text-zinc-600 border-zinc-200/80',  // 提供 neutral 的值或类型约束。
  blue: 'bg-indigo-50 text-indigo-700 border-indigo-200/80',  // 提供 blue 的值或类型约束。
  green: 'bg-emerald-50 text-emerald-700 border-emerald-200/80',  // 提供 green 的值或类型约束。
  amber: 'bg-amber-50 text-amber-700 border-amber-200/80',  // 提供 amber 的值或类型约束。
  red: 'bg-red-50 text-red-700 border-red-200/80',  // 提供 red 的值或类型约束。
};  // 结束或衔接当前声明、表达式或组件参数。

export function Badge({ tone = 'neutral', className, ...props }: BadgeProps) {  // 声明 Badge 的调用入口及其输入约定。
  return (  // 返回当前状态下的组件内容。
    <span /* 渲染行内文字或图标。 */
      className={cn(  // 设置保持组件基础样式并合并局部样式。
        'inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-medium tracking-tight',  // 使用这段固定文本、标签或类名。
        toneClasses[tone],  // 补全当前数据结构或表达式的这一项。
        className,  // 补全当前数据结构或表达式的这一项。
      )} /* 结束或衔接当前声明、表达式或组件参数。 */
      {...props} /* 补全当前数据结构或表达式的这一项。 */
    />  // 结束或衔接当前声明、表达式或组件参数。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
