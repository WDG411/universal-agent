// 保留原生字段校验和输入属性，只集中管理视觉样式。

import type { InputHTMLAttributes } from 'react';  // 使用 React 的状态和生命周期能力。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

export function Input({ className, ...props }: InputHTMLAttributes<HTMLInputElement>) {  // 声明 Input 的调用入口及其输入约定。
  return (  // 返回当前状态下的组件内容。
    <input /* 渲染 input 组件或元素。 */
      className={cn(  // 设置保持组件基础样式并合并局部样式。
        'h-9 w-full rounded-lg border border-zinc-200 bg-white px-3 text-sm text-zinc-900 placeholder:text-zinc-400 transition-colors focus:border-zinc-400 focus:outline-none focus:ring-2 focus:ring-zinc-900/10 disabled:bg-zinc-100 disabled:text-zinc-400',  // 使用这段固定文本、标签或类名。
        className,  // 补全当前数据结构或表达式的这一项。
      )} /* 结束或衔接当前声明、表达式或组件参数。 */
      {...props} /* 补全当前数据结构或表达式的这一项。 */
    />  // 结束或衔接当前声明、表达式或组件参数。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
