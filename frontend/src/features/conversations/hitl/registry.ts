// 根据服务端中断类型匹配人工交互卡片。卡片共享统一的中断与决策协议。

import { createElement, type ComponentType } from 'react';  // 使用 React 的状态和生命周期能力。
import type { InterruptKind } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { ApprovalCard, type HitlCardProps } from './components/ApprovalCard';  // 引入 ./components/ApprovalCard 提供的能力。
import { EditArgsCard } from './components/EditArgsCard';  // 引入 ./components/EditArgsCard 提供的能力。
import { UserInputCard } from './components/UserInputCard';  // 引入 ./components/UserInputCard 提供的能力。

const hitlCardRegistry: Record<InterruptKind, ComponentType<HitlCardProps>> = {  // 计算或保存 hitlCardRegistry。
  approval: ApprovalCard,  // 提供 approval 的值或类型约束。
  edit: EditArgsCard,  // 提供 edit 的值或类型约束。
  input: UserInputCard,  // 记录正在编辑的输入值。
};  // 结束或衔接当前声明、表达式或组件参数。

export function HitlInterruptRenderer(props: HitlCardProps) {  // 声明 HitlInterruptRenderer 的调用入口及其输入约定。
  const CardComponent = hitlCardRegistry[props.interrupt.kind] ?? ApprovalCard;  // 计算或保存 CardComponent。
  return createElement(CardComponent, props);  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。
