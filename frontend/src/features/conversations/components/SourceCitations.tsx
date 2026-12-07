// 正文内联引用编号按钮：点击直接在右侧多标签工作面板中打开对应来源溯源标签页，不再弹出浮层卡片或弹窗。

import type { KnowledgeSource } from '@/protocol/events';
import { cn } from '@/shared/lib/cn';

interface InlineCitationProps {
  source: KnowledgeSource;
  number: number;
  kbName?: string;
  onInspect?: (parentId: string) => void;
}

export function InlineCitation({
  source,
  number,
  kbName,
  onInspect,
}: InlineCitationProps) {
  const sectionText = source.section_path.join(' › ');
  const prefix = kbName ? `${kbName} · ` : '';
  const tooltip = sectionText
    ? `[${number}] ${prefix}${source.file_name} · ${sectionText}`
    : `[${number}] ${prefix}${source.file_name}`;

  return (
    <button
      type="button"
      title={tooltip}
      aria-label={`在侧边栏查看来源 ${number}：${source.file_name}`}
      onClick={() => onInspect?.(source.parent_id)}
      className={cn(
        'mx-0.5 inline-flex h-[1.15rem] min-w-[1.15rem] -translate-y-[0.08em] cursor-pointer items-center justify-center rounded-md px-1.5 align-middle font-mono text-[10px] font-semibold leading-none transition-all',
        'bg-indigo-50 text-indigo-700 ring-1 ring-inset ring-indigo-200/90',
        'hover:bg-indigo-600 hover:text-white hover:ring-indigo-600',
        'focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-indigo-500',
      )}
    >
      {number}
    </button>
  );
}
