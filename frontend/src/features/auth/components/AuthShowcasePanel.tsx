// 登录页左侧产品展示矩阵（仅大屏展示，遵循暖纸面/炭黑与暖陶土设计令牌）。

import authShowcaseImg from '@/assets/auth-showcase.jpg';
import { cn } from '@/shared/lib/cn';

const CAPABILITY_CARDS = [
  { label: '模型编排', value: '按场景自由切换', tone: 'text-on-surface' },
  { label: '知识检索', value: '双路召回可溯源', tone: 'text-success' },
  { label: '数据隐私', value: '独立密钥隔离', tone: 'text-primary' },
] as const;

export function AuthShowcasePanel() {
  return (
    <section className="hidden flex-col justify-between border-r border-outline-variant bg-surface-container-low p-8 lg:col-span-7 lg:flex dark:bg-surface-container">
      <div className="overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest dark:bg-surface-container-low">
        <img
          src={authShowcaseImg}
          alt="Universal Agent 多模型与知识库协同工作台"
          className="aspect-[4/3] w-full object-cover"
        />
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-outline-variant bg-surface-container-lowest px-4 py-3.5 dark:bg-surface-container-low">
          <div>
            <p className="text-[11px] font-medium text-primary">一站式智能体空间</p>
            <h2 className="font-headline mt-0.5 text-[15px] font-semibold text-on-surface">
              多模型对话、私有知识库与可控执行
            </h2>
          </div>
        </div>
      </div>

      <div className="mt-5 grid grid-cols-3 gap-3">
        {CAPABILITY_CARDS.map((card) => (
          <div
            key={card.label}
            className="rounded-xl border border-outline-variant bg-surface-container-lowest p-3.5 dark:bg-surface-container-low"
          >
            <div className="text-[11px] font-medium text-on-surface-variant">{card.label}</div>
            <div className={cn('mt-1 text-xs font-semibold', card.tone)}>{card.value}</div>
          </div>
        ))}
      </div>
    </section>
  );
}
