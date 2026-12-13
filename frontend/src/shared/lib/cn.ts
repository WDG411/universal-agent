// 按条件组合通用组件的默认类名和调用方样式。

import { clsx, type ClassValue } from 'clsx';  // 引入 clsx 提供的能力。
import { twMerge } from 'tailwind-merge';  // 引入 tailwind-merge 提供的能力。

export function cn(...inputs: ClassValue[]): string {  // 声明 cn 的调用入口及其输入约定。
  return twMerge(clsx(inputs));  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。
