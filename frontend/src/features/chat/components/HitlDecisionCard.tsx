import { useState } from 'react';
import { Check, ShieldQuestion, X } from 'lucide-react';
import type { HitlApprovalPayload } from '@/protocol/conversations';
import { PillBadge } from '@/shared/components/PillBadge';

interface HitlDecisionCardProps {
  payload: HitlApprovalPayload;
  onDecide: (approvalId: string, decision: 'approved' | 'rejected') => Promise<void>;
}

const RISK_LABEL: Record<HitlApprovalPayload['risk_level'], { text: string; tone: 'neutral' | 'warning' | 'danger' }> = {
  low: { text: '低风险', tone: 'neutral' },
  medium: { text: '中风险', tone: 'warning' },
  high: { text: '高风险', tone: 'danger' },
};

export function HitlDecisionCard({ payload, onDecide }: HitlDecisionCardProps) {
  const [submitting, setSubmitting] = useState(false);
  const riskMeta = RISK_LABEL[payload.risk_level];

  async function handleAction(decision: 'approved' | 'rejected') {
    setSubmitting(true);
    try {
      await onDecide(payload.approval_id, decision);
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="mt-3 rounded-xl border border-slate-200 bg-slate-50 p-3.5 text-sm">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 font-medium text-slate-900">
          <ShieldQuestion className="h-4 w-4 text-sky-600" />
          <span>人工确认：{payload.tool_name}</span>
        </div>
        <PillBadge tone={riskMeta.tone}>{riskMeta.text}</PillBadge>
      </div>

      <p className="mt-1.5 text-xs text-slate-600">{payload.summary}</p>

      <pre className="mt-2.5 max-h-40 overflow-auto rounded-lg bg-slate-900 p-2.5 text-[11px] text-slate-100">
        {JSON.stringify(payload.arguments, null, 2)}
      </pre>

      <div className="mt-3 flex items-center justify-end gap-2">
        {payload.status === 'pending' ? (
          <>
            <button
              type="button"
              disabled={submitting}
              onClick={() => void handleAction('rejected')}
              className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 disabled:opacity-50"
            >
              <X className="h-3.5 w-3.5" />
              拒绝执行
            </button>
            <button
              type="button"
              disabled={submitting}
              onClick={() => void handleAction('approved')}
              className="inline-flex items-center gap-1 rounded-lg bg-slate-900 px-3 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
            >
              <Check className="h-3.5 w-3.5" />
              批准执行
            </button>
          </>
        ) : (
          <PillBadge tone={payload.status === 'approved' ? 'success' : 'danger'}>
            {payload.status === 'approved' ? '已批准' : '已拒绝'}
          </PillBadge>
        )}
      </div>
    </div>
  );
}
