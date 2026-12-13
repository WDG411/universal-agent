import { ShieldAlert } from 'lucide-react';
import type { ComplianceReplacement } from '@/protocol/conversations';
import { PillBadge } from '@/shared/components/PillBadge';

interface ComplianceAlertCardProps {
  compliance: ComplianceReplacement;
}

export function ComplianceAlertCard({ compliance }: ComplianceAlertCardProps) {
  return (
    <div className="rounded-xl border border-amber-200 bg-amber-50/80 p-3.5 text-sm text-amber-950">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 font-medium">
          <ShieldAlert className="h-4 w-4 shrink-0 text-amber-600" />
          <span>内容已由异步合规审计替换</span>
        </div>
        <PillBadge tone="warning">{compliance.reason_label}</PillBadge>
      </div>
      <p className="mt-2 text-xs leading-relaxed text-amber-900">
        {compliance.replacement_text}
      </p>
      <div className="mt-2 text-[11px] text-amber-700">
        策略编码：{compliance.reason_code} · 更新时间：
        {new Date(compliance.replaced_at).toLocaleTimeString('zh-CN', { hour12: false })}
      </div>
    </div>
  );
}
