// 保留 HTML 按钮属性，集中复用大小、视觉变体、禁用和交互反馈。

import type { ButtonHTMLAttributes } from 'react';  // 使用 React 的状态和生命周期能力。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'outline';  // 声明 ButtonVariant 的调用入口及其输入约定。
type ButtonSize = 'sm' | 'md' | 'icon';  // 声明 ButtonSize 的调用入口及其输入约定。

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {  // 定义 ButtonProps 所使用的字段或可选类型。
  variant?: ButtonVariant;  // 提供 variant 的值或类型约束。
  size?: ButtonSize;  // 提供 size 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

const variantClasses: Record<ButtonVariant, string> = {  // 计算或保存 variantClasses。
  primary:  // 提供 primary 的值或类型约束。
    'bg-zinc-900 text-white shadow-2xs hover:bg-zinc-800 active:scale-[0.98] disabled:bg-zinc-300 disabled:text-zinc-50',  // 使用这段固定文本、标签或类名。
  secondary:  // 提供 secondary 的值或类型约束。
    'bg-zinc-100 text-zinc-800 hover:bg-zinc-200/80 active:scale-[0.98] disabled:opacity-50',  // 使用这段固定文本、标签或类名。
  outline:  // 提供 outline 的值或类型约束。
    'border border-zinc-200 bg-white text-zinc-700 shadow-2xs hover:bg-zinc-50 hover:border-zinc-300 active:scale-[0.98] disabled:opacity-50',  // 使用这段固定文本、标签或类名。
  ghost:  // 提供 ghost 的值或类型约束。
    'text-zinc-600 hover:bg-zinc-100 hover:text-zinc-950 disabled:opacity-50',  // 使用这段固定文本、标签或类名。
  danger:  // 提供 danger 的值或类型约束。
    'bg-red-600 text-white shadow-2xs hover:bg-red-700 active:scale-[0.98] disabled:bg-red-300',  // 使用这段固定文本、标签或类名。
};  // 结束或衔接当前声明、表达式或组件参数。

const sizeClasses: Record<ButtonSize, string> = {  // 计算或保存 sizeClasses。
  sm: 'h-8 px-3 text-xs rounded-lg',  // 提供 sm 的值或类型约束。
  md: 'h-9 px-4 text-sm rounded-lg',  // 提供 md 的值或类型约束。
  icon: 'h-8 w-8 p-0 rounded-lg',  // 提供 icon 的值或类型约束。
};  // 结束或衔接当前声明、表达式或组件参数。

export function Button({  // 声明 Button 的调用入口及其输入约定。
  variant = 'primary',  // 提供 variant 的值或类型约束。
  size = 'md',  // 提供 size 的值或类型约束。
  className,  // 补全当前数据结构或表达式的这一项。
  // 普通按钮默认不提交所在表单，实际提交入口显式指定 submit。
  type = 'button',  // 设置声明控件语义或载荷类型。
  ...props  // 展开已有属性，供当前对象或组件复用。
}: ButtonProps) {  // 补全当前数据结构或表达式的这一项。
  return (  // 返回当前状态下的组件内容。
    <button /* 显示可操作按钮。 */
      type={type} /* 设置声明控件语义或载荷类型。 */
      className={cn(  // 设置保持组件基础样式并合并局部样式。
        'inline-flex items-center justify-center gap-1.5 font-medium transition-all duration-150 cursor-pointer disabled:cursor-not-allowed',  // 使用这段固定文本、标签或类名。
        variantClasses[variant],  // 补全当前数据结构或表达式的这一项。
        sizeClasses[size],  // 补全当前数据结构或表达式的这一项。
        className,  // 补全当前数据结构或表达式的这一项。
      )} /* 结束或衔接当前声明、表达式或组件参数。 */
      {...props} /* 补全当前数据结构或表达式的这一项。 */
    />  // 结束或衔接当前声明、表达式或组件参数。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
