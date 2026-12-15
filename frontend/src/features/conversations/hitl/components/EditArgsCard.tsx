// 允许用户检查并编辑图节点参数，校验 JSON 后发送 edit 决策。

import { useState } from 'react';
import { CheckCircle2, XCircle } from 'lucide-react';
import { motion } from 'motion/react';
import type { JsonObject } from '@/protocol/events';
import type { HitlCardProps } from './ApprovalCard';

export function EditArgsCard({ interrupt, disabled, onSubmit }: HitlCardProps) {
  const [draft, setDraft] = useState(() => JSON.stringify(interrupt.payload, null, 2));
  const [parseError, setParseError] = useState<string | null>(null);

  function handleConfirm() {
    try {
      const parsed = JSON.parse(draft) as JsonObject;
      if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
        setParseError('必须是 JSON 对象');
        return;
      }
      setParseError(null);
      onSubmit({ action: 'edit', data: parsed });
    } catch {
      setParseError('JSON 格式无效，请检查后重试');
    }
  }

  return (
    <motion.article
      initial={{ opacity: 0, y: 10, scale: 0.99 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 6, scale: 0.99 }}
      transition={{ duration: 0.18, ease: [0.2, 0, 0, 1] }}
      className="flex flex-col gap-3.5 rounded-2xl border border-outline-variant bg-surface-container-low p-4 shadow-float"
    >
      <header className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <h3 className="font-headline text-[15px] font-semibold text-on-surface">
            {interrupt.title}
          </h3>
          <p className="mt-0.5 text-xs text-on-surface-variant">参数修订 · edit_args</p>
        </div>
        <span className="inline-flex shrink-0 items-center rounded-full bg-primary/14 px-2.5 py-0.5 font-mono text-[11px] font-medium text-primary">
          interrupt
        </span>
      </header>

      {interrupt.description && (
        <p className="text-[13px] leading-relaxed text-on-surface-variant">{interrupt.description}</p>
      )}

      <div className="flex flex-col gap-1.5 rounded-xl border border-outline-variant bg-surface-container-lowest p-3 dark:bg-surface-container">
        <label className="text-[11px] font-medium text-on-surface-variant">
          修订 decision.data 载荷 (JSON)
        </label>
        <textarea
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          rows={5}
          disabled={disabled}
          className="w-full rounded-lg border border-outline-variant bg-surface-container-low p-2.5 font-mono text-xs leading-relaxed text-on-surface focus:border-primary focus:bg-surface-container-lowest focus:outline-none focus:ring-2 focus:ring-primary/20 disabled:opacity-60 dark:bg-surface-container-high"
        />
        {parseError && <p className="text-xs font-medium text-error">{parseError}</p>}
      </div>

      <footer className="flex flex-wrap items-center justify-end gap-2">
        <button
          type="button"
          disabled={disabled}
          onClick={handleConfirm}
          className="inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-full bg-primary px-4 text-xs font-medium text-on-primary shadow-subtle transition-colors hover:bg-primary-container hover:text-on-primary-container disabled:cursor-not-allowed disabled:bg-surface-container-high disabled:text-on-surface-variant/50"
        >
          <CheckCircle2 className="size-3.5" />
          <span>应用修订并继续</span>
        </button>
        <button
          type="button"
          disabled={disabled}
          onClick={() => onSubmit({ action: 'reject', reason: '用户取消修订' })}
          className="inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-full border border-outline-variant bg-surface-container-lowest px-4 text-xs font-medium text-error transition-colors hover:bg-error-container/60 disabled:cursor-not-allowed disabled:opacity-50 dark:bg-surface-container"
        >
          <XCircle className="size-3.5" />
          <span>取消</span>
        </button>
      </footer>
    </motion.article>
  );
}
