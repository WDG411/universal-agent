import type { ReactNode } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Gauge, Pencil, Plus, Trash2 } from 'lucide-react';
import type { ModelConsoleResponse, ModelEntry, ModelPlatform } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import type { CatalogFilter } from './CatalogColumnFilter';
import { CatalogTable, type CatalogColumnMeta } from './CatalogTable';
import { modelKindLabel } from './labels';

interface ListActions<T> {
  onCreate: () => void;
  onEdit: (row: T) => void;
  onDelete: (row: T) => void;
}

function RowActions({ name, onEdit, onDelete, children }: {
  name: string;
  onEdit: () => void;
  onDelete: () => void;
  children?: ReactNode;
}) {
  return (
    <div className="flex items-center justify-center gap-1.5">
      {children}
      <Button variant="ghost" size="icon" className="size-8" aria-label={`编辑 ${name}`} onClick={onEdit}>
        <Pencil aria-hidden="true" className="size-3.5" />
      </Button>
      <Button variant="ghost" size="icon" className="size-8 hover:text-[#DC2626]" aria-label={`删除 ${name}`} onClick={onDelete}>
        <Trash2 aria-hidden="true" className="size-3.5" />
      </Button>
    </div>
  );
}

function formatQuotaCount(value: number): string {
  if (value >= 1_000_000) {
    const m = value / 1_000_000;
    return `${Number.isInteger(m) ? m : m.toFixed(2).replace(/\.?0+$/, '')}M`;
  }
  if (value >= 1_000) {
    const k = value / 1_000;
    return `${Number.isInteger(k) ? k : k.toFixed(2).replace(/\.?0+$/, '')}K`;
  }
  return String(value);
}

// 参考百炼官方视觉：上方主题色圆角进度条，下方紧贴左对齐无衬线「剩 X / 共 Y」文案；耗尽时显示「免费额度已用尽」。
function QuotaCell({ model }: { model: ModelEntry }) {
  const exhausted = Boolean(model.quota_exhausted);
  const total = model.quota_total;

  if (exhausted) {
    return (
      <div className="mx-auto flex w-full max-w-[168px] flex-col gap-1.5 text-left">
        <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#FEE2E2]">
          <div className="h-full w-0 rounded-full bg-[#DC2626]" />
        </div>
        <span className="text-xs font-medium text-[#DC2626]">免费额度已用尽</span>
      </div>
    );
  }

  if (total == null || total <= 0) {
    return <span className="text-xs text-[#94A3B8]">—</span>;
  }

  const used = Math.max(0, model.quota_used ?? 0);
  const remaining = model.quota_remaining ?? Math.max(0, total - used);
  if (remaining <= 0) {
    return (
      <div className="mx-auto flex w-full max-w-[168px] flex-col gap-1.5 text-left">
        <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#FEE2E2]" />
        <span className="text-xs font-medium text-[#DC2626]">免费额度已用尽</span>
      </div>
    );
  }

  const pct = Math.max(0, Math.min(100, Math.round((remaining / total) * 100)));
  const barColor = pct <= 10 ? 'bg-[#DC2626]' : pct <= 25 ? 'bg-[#D97706]' : 'bg-[#1D4ED8]';

  return (
    <div className="mx-auto flex w-full max-w-[168px] flex-col gap-1.5 text-left">
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#E2E8F0]">
        <div className={cn('h-full rounded-full transition-all', barColor)} style={{ width: `${pct}%` }} />
      </div>
      <div className="text-xs leading-none tabular-nums text-[#475569]">
        <span className="font-medium text-[#0F172A]">剩 {formatQuotaCount(remaining)}</span>
        <span className="mx-1 text-[#94A3B8]">/</span>
        <span>共 {formatQuotaCount(total)}</span>
      </div>
    </div>
  );
}

function formatExpiryDate(iso: string): { dateText: string; daysLeft: number } | null {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, '0');
  const day = String(date.getDate()).padStart(2, '0');
  const daysLeft = Math.ceil((date.getTime() - Date.now()) / 86_400_000);
  return { dateText: `${year}/${month}/${day}`, daysLeft };
}

function ExpiryCell({ model }: { model: ModelEntry }) {
  if (model.quota_reset_policy === 'monthly') {
    return <span className="text-xs font-medium text-[#0F766E]">每月刷新</span>;
  }
  if (!model.quota_expires_at) {
    return <span className="text-xs text-[#94A3B8]">—</span>;
  }
  const parsed = formatExpiryDate(model.quota_expires_at);
  if (!parsed) {
    return <span className="text-xs text-[#94A3B8]">—</span>;
  }
  return (
    <div className="flex flex-col items-center gap-0.5 text-xs tabular-nums">
      <span className="text-[#0F172A]">{parsed.dateText}</span>
      {parsed.daysLeft <= 0 ? (
        <span className="text-[11px] font-medium text-[#DC2626]">已过期</span>
      ) : (
        <span className={cn('text-[11px]', parsed.daysLeft <= 7 ? 'font-medium text-[#D97706]' : 'text-[#64748B]')}>
          剩余 {parsed.daysLeft} 天
        </span>
      )}
    </div>
  );
}

const byName = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

export function ModelList({ catalog, onCreate, onEdit, onDelete, onCreatePlatform }: ListActions<ModelEntry> & {
  catalog: ModelConsoleResponse;
  onCreatePlatform: () => void;
}) {
  const platformNames = new Map(catalog.platforms.map(({ id, name }) => [id, name]));
  const platformName = (model: ModelEntry) => platformNames.get(model.platform_id) ?? '未知平台';

  const platformOptions = Array.from(
    new Map(catalog.models.map((model) => [model.platform_id, platformName(model)])),
    ([value, label]) => ({ value, label }),
  );
  const typeOptions = Object.entries(modelKindLabel).map(([value, label]) => ({ value, label }));

  const filters: CatalogFilter<ModelEntry>[] = [
    { column: 'platform', label: '平台', options: platformOptions, valueOf: (row) => row.platform_id },
    { column: 'kind', label: '类型', options: typeOptions, valueOf: (row) => row.kind },
  ];

  const columns: ColumnDef<ModelEntry, unknown>[] = [
    {
      id: 'name',
      header: '模型',
      accessorKey: 'display_name',
      enableSorting: true,
      sortingFn: (a, b) => byName.compare(a.original.display_name, b.original.display_name),
      meta: { widthClass: 'w-[26%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => (
        <span className="font-mono text-[13px] font-medium text-[#0F172A]">{row.original.display_name}</span>
      ),
    },
    {
      id: 'platform',
      header: '平台',
      enableSorting: false,
      meta: { widthClass: 'w-[14%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <span className="text-[13px] text-[#0F172A]">{platformName(row.original)}</span>,
    },
    {
      id: 'kind',
      header: '类型',
      enableSorting: false,
      meta: { widthClass: 'w-[10%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <span className="text-[13px] text-[#475569]">{modelKindLabel[row.original.kind]}</span>,
    },
    {
      id: 'quota',
      header: '剩余额度',
      enableSorting: true,
      sortingFn: (a, b) => (a.original.quota_remaining ?? -1) - (b.original.quota_remaining ?? -1),
      meta: { widthClass: 'w-[22%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <QuotaCell model={row.original} />,
    },
    {
      id: 'expiry',
      header: '到期时间',
      enableSorting: true,
      sortingFn: (a, b) => {
        const score = (m: ModelEntry) => {
          if (m.quota_reset_policy === 'monthly') return Number.MAX_SAFE_INTEGER;
          return m.quota_expires_at ? new Date(m.quota_expires_at).getTime() : -1;
        };
        return score(a.original) - score(b.original);
      },
      meta: { widthClass: 'w-[16%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <ExpiryCell model={row.original} />,
    },
  ];

  if (catalog.can_manage) {
    columns.push({
      id: 'actions',
      header: '操作',
      enableSorting: false,
      meta: { widthClass: 'w-[12%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => (
        <RowActions
          name={row.original.display_name}
          onEdit={() => onEdit(row.original)}
          onDelete={() => onDelete(row.original)}
        />
      ),
    });
  }

  return (
    <CatalogTable
      label="模型"
      data={catalog.models}
      columns={columns}
      filters={filters}
      nameOf={(model) => model.display_name}
      searchText={(model) => model.display_name}
      searchPlaceholder="搜索模型名称"
      action={catalog.can_manage && (
        <Button size="sm" onClick={catalog.platforms.length ? onCreate : onCreatePlatform}>
          <Plus aria-hidden="true" className="size-3.5" />
          {catalog.platforms.length ? '新增模型' : '新增平台'}
        </Button>
      )}
    />
  );
}

export function PlatformList({ catalog, onCreate, onEdit, onDelete, onImport, onViewQuotas, importPending, importingId }: ListActions<ModelPlatform> & {
  catalog: ModelConsoleResponse;
  onImport: (platform: ModelPlatform) => void;
  onViewQuotas: (platform: ModelPlatform) => void;
  importPending: boolean;
  importingId?: string;
}) {
  const providers = new Map(catalog.providers.map((provider) => [provider.name, provider]));
  const providerName = (platform: ModelPlatform) => providers.get(platform.provider)?.label ?? platform.provider;

  const providerOptions = Array.from(
    new Map(catalog.platforms.map((platform) => [platform.provider, providerName(platform)])),
    ([value, label]) => ({ value, label }),
  );

  const filters: CatalogFilter<ModelPlatform>[] = [
    { column: 'provider', label: '提供商', options: providerOptions, valueOf: (row) => row.provider },
  ];

  const columns: ColumnDef<ModelPlatform, unknown>[] = [
    {
      id: 'name',
      header: '平台',
      accessorKey: 'name',
      enableSorting: true,
      sortingFn: (a, b) => byName.compare(a.original.name, b.original.name),
      meta: { widthClass: 'w-[30%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <span className="text-[13px] font-medium text-[#0F172A]">{row.original.name}</span>,
    },
    {
      id: 'provider',
      header: '提供商',
      enableSorting: false,
      meta: { widthClass: 'w-[25%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <span className="text-[13px] text-[#0F172A]">{providerName(row.original)}</span>,
    },
  ];

  if (catalog.can_manage) {
    columns.push({
      id: 'actions',
      header: '操作',
      enableSorting: false,
      meta: { widthClass: 'w-[45%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => (
        <RowActions
          name={row.original.name}
          onEdit={() => onEdit(row.original)}
          onDelete={() => onDelete(row.original)}
        >
          {row.original.provider === 'dashscope' && row.original.has_api_key && (
            <Button variant="outline" size="sm" onClick={() => onViewQuotas(row.original)}>
              <Gauge aria-hidden="true" className="size-3.5" /> 限流与定价
            </Button>
          )}
          {row.original.provider === 'dashscope' && (
            <Button variant="outline" size="sm" disabled={importPending} onClick={() => onImport(row.original)}>
              {importPending && importingId === row.original.id ? '正在同步…' : '同步百炼模型'}
            </Button>
          )}
        </RowActions>
      ),
    });
  }

  return (
    <CatalogTable
      label="平台"
      data={catalog.platforms}
      columns={columns}
      filters={filters}
      nameOf={(platform) => platform.name}
      searchText={(platform) => platform.name}
      searchPlaceholder="搜索平台名称"
      action={catalog.can_manage && (
        <Button size="sm" onClick={onCreate}>
          <Plus aria-hidden="true" className="size-3.5" />
          新增平台
        </Button>
      )}
    />
  );
}
