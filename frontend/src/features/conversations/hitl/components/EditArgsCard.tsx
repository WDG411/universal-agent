// 允许用户检查并编辑图节点参数，校验 JSON 后发送 edit 决策。

import { useState } from 'react';
import { Check, FilePenLine, X } from 'lucide-react';
import { motion } from 'motion/react';
import type { JsonObject } from '@/protocol/events';
import { Button } from '@/shared/components/ui/Button';
import type { HitlCardProps } from './ApprovalCard';

export function EditArgsCard({ interrupt, disabled, onSubmit }: HitlCardProps) {
  const [draft, setDraft] = useState(() => JSON.stringify(interrupt.payload, null, 2));
  const [parseError, setParseError] = useState<string | null>(null);

  // 先验证 JSON 参数，合法后才产生人工编辑决定。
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
    <motion.div
      initial={{ opacity: 0, y: 14, scale: 0.99 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 8, scale: 0.99 }}
      transition={{ type: 'spring', stiffness: 420, damping: 32 }}
      className="overflow-hidden rounded-2xl border border-zinc-200/90 bg-white shadow-[0_8px_32px_rgba(0,0,0,0.07)]"
    >
      <div className="flex items-center justify-between border-b border-zinc-100 bg-zinc-50/80 px-4 py-2.5">
        <div className="flex items-center gap-2">
          <div className="flex h-6 w-6 items-center justify-center rounded-lg bg-zinc-900 text-white">
            <FilePenLine className="h-3.5 w-3.5" />
          </div>
          <span className="text-xs font-semibold tracking-tight text-zinc-900">
            {interrupt.title}
          </span>
        </div>
        <span className="rounded-full border border-zinc-200 bg-white px-2 py-0.5 text-[10px] font-semibold text-zinc-600">
          参数修订
        </span>
      </div>

      <div className="p-4">
        {interrupt.description && (
          <p className="mb-3 text-[13px] leading-relaxed text-zinc-600">{interrupt.description}</p>
        )}
        <textarea
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          rows={5}
          disabled={disabled}
          className="mb-2.5 w-full rounded-xl border border-zinc-200 bg-zinc-900 p-3 font-mono text-xs leading-relaxed text-zinc-100 focus:border-zinc-500 focus:outline-none"
        />
        {parseError && <p className="mb-2.5 text-xs text-red-600">{parseError}</p>}
        <div className="flex items-center justify-end gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={disabled}
            onClick={() => onSubmit({ action: 'reject', reason: '用户取消修订' })}
            className="h-9 rounded-xl px-3.5"
          >
            <X className="h-3.5 w-3.5" />
            取消
          </Button>
          <Button size="sm" disabled={disabled} onClick={handleConfirm} className="h-9 rounded-xl px-4">
            <Check className="h-3.5 w-3.5" />
            应用修订并继续
          </Button>
        </div>
      </div>
    </motion.div>
  );
}
