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

function EntryStatus({ label, color, textTone }: { label: string; color: string; textTone: string }) {
  return (
    <span className={cn('inline-flex items-center justify-center gap-1.5 text-xs font-medium whitespace-nowrap', textTone)}>
      <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', color)} />
      {label}
    </span>
  );
}

const byName = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

const modelStatuses = {
  enabled: { label: '已启用', color: 'bg-[#059669]', textTone: 'text-[#0F766E]' },
  disabled: { label: '已停用', color: 'bg-slate-400', textTone: 'text-[#64748B]' },
};

function modelStatus(model: ModelEntry): keyof typeof modelStatuses {
  return model.enabled ? 'enabled' : 'disabled';
}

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
  const statusOptions = Object.entries(modelStatuses).map(([value, { label }]) => ({ value, label }));

  const filters: CatalogFilter<ModelEntry>[] = [
    { column: 'platform', label: '平台', options: platformOptions, valueOf: (row) => row.platform_id },
    { column: 'kind', label: '类型', options: typeOptions, valueOf: (row) => row.kind },
    { column: 'status', label: '状态', options: statusOptions, valueOf: (row) => modelStatus(row) },
  ];

  const columns: ColumnDef<ModelEntry, unknown>[] = [
    {
      id: 'name',
      header: '模型',
      accessorKey: 'display_name',
      enableSorting: true,
      sortingFn: (a, b) => byName.compare(a.original.display_name, b.original.display_name),
      meta: { widthClass: 'w-[34%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => (
        <span className="font-mono text-[13px] font-medium text-[#0F172A]">{row.original.display_name}</span>
      ),
    },
    {
      id: 'platform',
      header: '平台',
      enableSorting: false,
      meta: { widthClass: 'w-[18%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <span className="text-[13px] text-[#0F172A]">{platformName(row.original)}</span>,
    },
    {
      id: 'kind',
      header: '类型',
      enableSorting: false,
      meta: { widthClass: 'w-[16%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <span className="text-[13px] text-[#475569]">{modelKindLabel[row.original.kind]}</span>,
    },
    {
      id: 'status',
      header: '状态',
      enableSorting: false,
      meta: { widthClass: 'w-[16%]' } satisfies CatalogColumnMeta,
      cell: ({ row }) => <EntryStatus {...modelStatuses[modelStatus(row.original)]} />,
    },
  ];

  if (catalog.can_manage) {
    columns.push({
      id: 'actions',
      header: '操作',
      enableSorting: false,
      meta: { widthClass: 'w-[16%]' } satisfies CatalogColumnMeta,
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
      searchText={(model) => [model.display_name, model.upstream_name, platformName(model), modelKindLabel[model.kind]].join(' ')}
      searchPlaceholder="搜索模型、平台或类型"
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
  const endpoint = (platform: ModelPlatform) => catalog.can_manage
    ? platform.base_url ?? providers.get(platform.provider)?.default_base_url
    : undefined;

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
      searchText={(platform) => [platform.name, providerName(platform), endpoint(platform) ?? ''].join(' ')}
      searchPlaceholder="搜索平台或提供商"
      action={catalog.can_manage && (
        <Button size="sm" onClick={onCreate}>
          <Plus aria-hidden="true" className="size-3.5" />
          新增平台
        </Button>
      )}
    />
  );
}
