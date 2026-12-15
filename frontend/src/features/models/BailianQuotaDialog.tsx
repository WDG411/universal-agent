import { useEffect, useMemo, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import type { BailianModelQuotaView, ModelPlatform } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { useBailianQuotas } from './api';

function formatContext(tokens?: number | null): string {
  if (!tokens) return '—';
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(tokens % 1_000_000 === 0 ? 0 : 1)}M`;
  if (tokens >= 1_000) return `${Math.round(tokens / 1_000)}K`;
  return String(tokens);
}

function formatPrices(item: BailianModelQuotaView): string {
  if (!item.prices.length) return '—';
  const defaultGroup = item.prices.filter((p) => p.range_name === 'Default');
  const source = defaultGroup.length ? defaultGroup : item.prices;
  const primary = source.filter((p) => ['input_token', 'output_token', 'embedding_token', 'tts_input_token', 'tts_output_token'].includes(p.type));
  const picked = primary.length ? primary : source.slice(0, 2);
  return picked.map((p) => `${p.price_name || p.type} ¥${p.price}/${p.price_unit}`).join(' · ');
}

function formatLimits(item: BailianModelQuotaView): string {
  const parts: string[] = [];
  if (item.request_limit !== null && item.request_limit !== undefined) {
    const period = item.request_limit_period ? `${item.request_limit_period}s` : '周期';
    parts.push(`${item.request_limit.toLocaleString()} 次/${period}`);
  }
  if (item.usage_limit !== null && item.usage_limit !== undefined) {
    const period = item.usage_limit_period ? `${item.usage_limit_period}s` : '周期';
    const unit = item.usage_limit_field || 'tokens';
    parts.push(`${item.usage_limit.toLocaleString()} ${unit}/${period}`);
  }
  return parts.length ? parts.join(' · ') : '—';
}

export function BailianQuotaDialog({ platform, onClose }: { platform: ModelPlatform; onClose: () => void }) {
  const query = useBailianQuotas();
  const [keyword, setKeyword] = useState('');

  useEffect(() => {
    query.mutate(platform.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [platform.id]);

  const rows = useMemo(() => {
    const list = query.data?.models ?? [];
    const q = keyword.trim().toLowerCase();
    if (!q) return list;
    return list.filter((item) => item.model.toLowerCase().includes(q) || item.name.toLowerCase().includes(q));
  }, [keyword, query.data?.models]);

  return (
    <DialogContent
      title={`${platform.name} · 限流配额与定价`}
      description="数据实时来自百炼 /api/v1/models 与 /api/v1/models/limits 接口"
      className="flex max-h-[85dvh] w-[calc(100vw-2rem)] max-w-4xl flex-col"
    >
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <Input
          className="max-w-xs"
          placeholder="搜索模型名称或 ID"
          value={keyword}
          onChange={(event) => setKeyword(event.target.value)}
        />
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={query.isPending}
          onClick={() => query.mutate(platform.id)}
        >
          <RefreshCw aria-hidden="true" className={`size-3.5 ${query.isPending ? 'animate-spin' : ''}`} />
          刷新
        </Button>
      </div>

      {query.isPending && !query.data && (
        <p role="status" className="py-10 text-center text-sm text-on-surface-variant">正在查询百炼限流与定价信息…</p>
      )}
      {query.isError && (
        <p role="alert" className="rounded-xl border border-error/25 bg-error-container px-3 py-2 text-sm text-on-error-container">
          {query.error.message}
        </p>
      )}
      {query.data && (
        <div className="min-h-0 flex-1 overflow-auto rounded-xl border border-outline-variant">
          <table className="w-full border-separate border-spacing-0 text-left text-xs">
            <thead className="sticky top-0 bg-surface-container-low text-on-surface-variant dark:bg-surface-container">
              <tr>
                <th className="border-r border-b border-outline-variant px-3 py-2 font-medium">模型</th>
                <th className="border-r border-b border-outline-variant px-3 py-2 font-medium whitespace-nowrap">上下文</th>
                <th className="border-r border-b border-outline-variant px-3 py-2 font-medium">限流配额（QPM / TPM）</th>
                <th className="border-b border-outline-variant px-3 py-2 font-medium">参考单价</th>
              </tr>
            </thead>
            <tbody>
              {rows.length === 0 ? (
                <tr>
                  <td colSpan={4} className="px-3 py-8 text-center text-on-surface-variant">未匹配到模型记录</td>
                </tr>
              ) : rows.map((item) => (
                <tr key={item.model} className="hover:bg-surface-container-low/70 [&:last-child>td]:border-b-0">
                  <td className="border-r border-b border-outline-variant px-3 py-2.5">
                    <div className="font-medium text-on-surface">{item.name}</div>
                    {item.name !== item.model && <div className="font-mono text-[11px] text-on-surface-variant">{item.model}</div>}
                  </td>
                  <td className="border-r border-b border-outline-variant px-3 py-2.5 whitespace-nowrap tabular-nums text-on-surface">{formatContext(item.context_window)}</td>
                  <td className="border-r border-b border-outline-variant px-3 py-2.5 tabular-nums text-on-surface">{formatLimits(item)}</td>
                  <td className="border-b border-outline-variant px-3 py-2.5 text-on-surface-variant">{formatPrices(item)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      <div className="mt-4 flex justify-end border-t border-outline-variant pt-3">
        <Button type="button" variant="outline" size="sm" onClick={onClose}>关闭</Button>
      </div>
    </DialogContent>
  );
}
