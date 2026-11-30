import { createElement, type ComponentType } from 'react';
import type { InterruptKind } from '@/protocol/events';
import { ApprovalCard, type HitlCardProps } from './components/ApprovalCard';
import { EditArgsCard } from './components/EditArgsCard';
import { UserInputCard } from './components/UserInputCard';

const hitlCardRegistry: Record<InterruptKind, ComponentType<HitlCardProps>> = {
  approval: ApprovalCard,
  edit: EditArgsCard,
  input: UserInputCard,
};

export function HitlInterruptRenderer(props: HitlCardProps) {
  const CardComponent = hitlCardRegistry[props.interrupt.kind] ?? ApprovalCard;
  return createElement(CardComponent, props);
}
