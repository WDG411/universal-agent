// 登录页左侧产品展示矩阵（仅大屏展示，遵循 Stitch 暖纸面/暖炭黑与暖陶土设计令牌）。

import authShowcaseImg from '@/assets/auth-showcase.jpg';

const CAPABILITY_CARDS = [
  { label: '模型编排', value: '按场景自由切换' },
  { label: '知识检索', value: '双路召回可溯源' },
  { label: '数据隐私', value: '独立密钥隔离' },
] as const;

export function AuthShowcasePanel() {
  return (
    <section className="hidden flex-col justify-between border-r border-outline-variant bg-surface-container-low p-8 lg:col-span-7 lg:flex dark:bg-surface-container">
      <div className="overflow-hidden rounded-[16px] border border-outline-variant bg-surface-container-lowest">
        <img
          src={authShowcaseImg}
          alt="Universal Agent 多模型与知识库协同工作台"
          className="aspect-[4/3] w-full object-cover"
        />
        <div className="border-t border-outline-variant bg-surface-container-lowest px-4 py-3">
          <p className="text-[11px] leading-[14px] font-medium tracking-[0.3px] text-primary">
            一站式智能体空间
          </p>
          <h2 className="font-headline mt-1 text-[16px] leading-[22px] font-semibold text-on-surface">
            多模型对话、私有知识库与可控执行
          </h2>
        </div>
      </div>

      <div className="mt-6 grid grid-cols-3 items-stretch gap-3">
        {CAPABILITY_CARDS.map((card) => (
          <div
            key={card.label}
            className="h-full rounded-[16px] border border-outline-variant bg-surface-container-lowest p-3"
          >
            <div className="text-[11px] leading-[14px] font-medium tracking-[0.3px] text-on-surface-variant">
              {card.label}
            </div>
            <div className="mt-1 text-[12px] leading-[16px] font-medium tracking-[0.2px] text-primary">
              {card.value}
            </div>
          </div>
        ))}
      </div>
    </section>
  );
}
