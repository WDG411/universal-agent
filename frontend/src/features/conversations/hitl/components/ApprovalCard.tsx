// 收集授权或拒绝决定，交由服务端恢复到对应人工等待位置。

import { useState } from 'react';
import { CheckCircle2, ChevronDown, ChevronRight, XCircle } from 'lucide-react';
import { motion } from 'motion/react';
import type { InterruptPayload, ResumeDecision } from '@/protocol/events';

export interface HitlCardProps {
  interrupt: InterruptPayload;
  disabled?: boolean;
  onSubmit: (decision: ResumeDecision) => void;
}

export function ApprovalCard({ interrupt, disabled, onSubmit }: HitlCardProps) {
  const [reason, setReason] = useState('');
  const [showDetails, setShowDetails] = useState(false);

  const payloadEntries = Object.entries(interrupt.payload).filter(([k]) => k !== 'question');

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
          <p className="mt-0.5 text-xs text-on-surface-variant">等待人工确认 · approval</p>
        </div>
        <span className="inline-flex shrink-0 items-center rounded-full bg-primary/14 px-2.5 py-0.5 font-mono text-[11px] font-medium text-primary">
          interrupt
        </span>
      </header>

      {interrupt.description && (
        <p className="text-sm leading-relaxed text-on-surface">
          {interrupt.description}
        </p>
      )}

      {payloadEntries.length > 0 && (
        <div>
          <button
            type="button"
            onClick={() => setShowDetails((prev) => !prev)}
            className="inline-flex cursor-pointer items-center gap-1 text-xs font-medium text-on-surface-variant transition-colors hover:text-primary"
          >
            {showDetails ? <ChevronDown className="size-3.5" /> : <ChevronRight className="size-3.5" />}
            <span>查看附加参数</span>
          </button>
          {showDetails && (
            <pre className="mt-2 max-h-40 overflow-auto rounded-xl border border-outline-variant bg-surface-container-lowest p-3 font-mono text-[11px] leading-relaxed text-on-surface dark:bg-surface-container">
              {JSON.stringify(interrupt.payload, null, 2)}
            </pre>
          )}
        </div>
      )}

      <div className="flex flex-col gap-2.5 pt-0.5 sm:flex-row sm:items-center">
        <input
          type="text"
          value={reason}
          onChange={(e) => setReason(e.target.value)}
          placeholder="可选：填写备注或拒绝理由…"
          disabled={disabled}
          className="h-9 flex-1 rounded-full border border-outline-variant bg-surface-container-lowest px-3.5 text-xs text-on-surface placeholder:text-on-surface-variant/65 focus:border-primary focus:outline-none focus:ring-2 focus:ring-primary/20 disabled:bg-surface-container dark:bg-surface-container"
        />
        <div className="flex shrink-0 flex-wrap items-center justify-end gap-2">
          <button
            type="button"
            disabled={disabled}
            onClick={() => onSubmit({ action: 'approve', reason: reason.trim() || null })}
            className="inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-full bg-primary px-4 text-xs font-medium text-on-primary shadow-subtle transition-colors hover:bg-primary-container hover:text-on-primary-container disabled:cursor-not-allowed disabled:bg-surface-container-high disabled:text-on-surface-variant/50"
          >
            <CheckCircle2 className="size-3.5" />
            <span>确认并继续</span>
          </button>
          <button
            type="button"
            disabled={disabled}
            onClick={() => onSubmit({ action: 'reject', reason: reason.trim() || null })}
            className="inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-full border border-outline-variant bg-surface-container-lowest px-4 text-xs font-medium text-error transition-colors hover:bg-error-container/60 disabled:cursor-not-allowed disabled:opacity-50 dark:bg-surface-container"
          >
            <XCircle className="size-3.5" />
            <span>拒绝</span>
          </button>
        </div>
      </div>
    </motion.article>
  );
}
