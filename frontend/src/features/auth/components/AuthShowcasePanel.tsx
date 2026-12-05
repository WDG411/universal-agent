// 登录页左侧产品展示矩阵（仅大屏展示）。

import authShowcaseImg from '@/assets/auth-showcase.jpg';
import { cn } from '@/shared/lib/cn';

const CAPABILITY_CARDS = [
  { label: '模型编排', value: '按场景自由切换', tone: 'text-[#0F172A]' },
  { label: '知识检索', value: '双路召回可溯源', tone: 'text-[#0F766E]' },
  { label: '数据隐私', value: '独立密钥隔离', tone: 'text-[#1D4ED8]' },
] as const;

export function AuthShowcasePanel() {
  return (
    <div className="hidden flex-col justify-between border-r border-[#E2E8F0] bg-[#F1F5F9]/50 p-8 lg:col-span-7 lg:flex">
      <div className="overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
        <img
          src={authShowcaseImg}
          alt="Universal Agent 多模型与知识库协同工作台"
          className="aspect-[4/3] w-full object-cover"
        />
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[#E2E8F0] bg-white px-4 py-3">
          <div>
            <p className="text-[11px] font-medium text-[#1D4ED8]">一站式智能体空间</p>
            <h2 className="font-headline mt-0.5 text-[15px] font-semibold text-[#0F172A]">
              多模型对话、私有知识库与可控执行
            </h2>
          </div>
        </div>
      </div>

      <div className="mt-5 grid grid-cols-3 gap-3">
        {CAPABILITY_CARDS.map((card) => (
          <div
            key={card.label}
            className="rounded-lg border border-[#E2E8F0] bg-white p-3"
          >
            <div className="text-[11px] font-medium text-[#475569]">{card.label}</div>
            <div className={cn('mt-1 text-xs font-medium', card.tone)}>{card.value}</div>
          </div>
        ))}
      </div>
    </div>
  );
}
