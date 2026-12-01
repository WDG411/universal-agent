// 收集授权或拒绝决定，交由服务端恢复到对应人工等待位置。

import { useState } from 'react';
import { Check, ChevronDown, ChevronRight, ShieldAlert, X } from 'lucide-react';
import { motion } from 'motion/react';
import type { InterruptPayload, ResumeDecision } from '@/protocol/events';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';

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
    <motion.div
      initial={{ opacity: 0, y: 14, scale: 0.99 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 8, scale: 0.99 }}
      transition={{ type: 'spring', stiffness: 420, damping: 32 }}
      className="overflow-hidden rounded-2xl border border-zinc-200/90 bg-white shadow-[0_8px_32px_rgba(0,0,0,0.07)] ring-1 ring-amber-500/15"
    >
      <div className="flex items-center justify-between border-b border-zinc-100 bg-amber-50/50 px-4 py-2.5">
        <div className="flex items-center gap-2">
          <div className="flex h-6 w-6 items-center justify-center rounded-lg bg-amber-500 text-white">
            <ShieldAlert className="h-3.5 w-3.5" />
          </div>
          <span className="text-xs font-semibold tracking-tight text-zinc-900">
            {interrupt.title}
          </span>
        </div>
        <span className="rounded-full border border-amber-200 bg-amber-50 px-2 py-0.5 text-[10px] font-semibold text-amber-700">
          操作确认
        </span>
      </div>

      <div className="p-4">
        {interrupt.description && (
          <p className="mb-3 text-[13.5px] leading-relaxed text-zinc-800">
            {interrupt.description}
          </p>
        )}

        {payloadEntries.length > 0 && (
          <div className="mb-3">
            <button
              type="button"
              onClick={() => setShowDetails((prev) => !prev)}
              className="mb-1.5 inline-flex items-center gap-1 text-[11px] font-medium text-zinc-500 hover:text-zinc-800 cursor-pointer"
            >
              {showDetails ? (
                <ChevronDown className="h-3.5 w-3.5" />
              ) : (
                <ChevronRight className="h-3.5 w-3.5" />
              )}
              <span>查看附加参数</span>
            </button>
            {showDetails && (
              <pre className="max-h-40 overflow-auto rounded-xl border border-zinc-200 bg-zinc-900 p-3 font-mono text-[11px] text-zinc-100">
                {JSON.stringify(interrupt.payload, null, 2)}
              </pre>
            )}
          </div>
        )}

        <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
          <Input
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            placeholder="可选：填写备注或拒绝理由..."
            disabled={disabled}
            className="h-9 flex-1 rounded-xl text-xs"
          />
          <div className="flex shrink-0 items-center justify-end gap-2">
            <Button
              size="sm"
              variant="outline"
              disabled={disabled}
              onClick={() => onSubmit({ action: 'reject', reason: reason.trim() || null })}
              className="h-9 rounded-xl border-red-200 px-3.5 text-red-600 hover:border-red-300 hover:bg-red-50"
            >
              <X className="h-3.5 w-3.5" />
              拒绝
            </Button>
            <Button
              size="sm"
              disabled={disabled}
              onClick={() => onSubmit({ action: 'approve', reason: reason.trim() || null })}
              className="h-9 rounded-xl px-4"
            >
              <Check className="h-3.5 w-3.5" />
              同意继续
            </Button>
          </div>
        </div>
      </div>
    </motion.div>
  );
}
