import type { ReactNode } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Gauge, Pencil, Plus, Trash2 } from 'lucide-react';
import type { ModelConsoleResponse, ModelEntry, ModelPlatform } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { CatalogTable } from './CatalogTable';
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
    <div className="flex items-center justify-end gap-1.5">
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

function EntryName({ name, mono = false }: { name: string; mono?: boolean }) {
  return (
    <div
      className={cn(
        'truncate font-medium text-[#0F172A]',
        mono && 'font-mono text-[13px]',
      )}
      title={name}
    >
      {name}
    </div>
  );
}

function EntryStatus({ label, color, textTone }: { label: string; color: string; textTone: string }) {
  return (
    <span className={cn('inline-flex items-center gap-1.5 text-xs font-medium whitespace-nowrap', textTone)}>
      <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', color)} />
      {label}
    </span>
  );
}

const modelTypes = Object.entries(modelKindLabel).map(([value, label]) => ({ value, label }));
const modelStatuses = {
  enabled: { label: '已启用', color: 'bg-[#059669]', textTone: 'text-[#0F766E]' },
  disabled: { label: '已停用', color: 'bg-slate-400', textTone: 'text-[#64748B]' },
};
const statusOptions = Object.entries(modelStatuses).map(([value, { label }]) => ({ value, label }));

const MODEL_COLUMN_WIDTHS: Record<string, string> = {
  name: 'w-[38%]',
  platform: 'w-[18%]',
  kind: 'w-[16%]',
  status: 'w-[14%]',
  actions: 'w-[14%]',
};

const PLATFORM_COLUMN_WIDTHS: Record<string, string> = {
  name: 'w-[30%]',
  provider: 'w-[28%]',
  actions: 'w-[42%]',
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
  const columns: ColumnDef<ModelEntry>[] = [
    { id: 'name', header: '模型', cell: ({ row: { original: model } }) => <EntryName name={model.display_name} mono /> },
    { id: 'platform', header: '平台', cell: ({ row }) => <span className="truncate whitespace-nowrap text-[#0F172A]">{platformName(row.original)}</span> },
    { id: 'kind', header: '类型', cell: ({ row }) => <span className="whitespace-nowrap text-[#475569]">{modelKindLabel[row.original.kind]}</span> },
    { id: 'status', header: '状态', cell: ({ row }) => <EntryStatus {...modelStatuses[modelStatus(row.original)]} /> },
  ];
  if (catalog.can_manage) {
    columns.push({ id: 'actions', header: '操作', cell: ({ row: { original: model } }) => (
      <RowActions name={model.display_name} onEdit={() => onEdit(model)} onDelete={() => onDelete(model)} />
    ) });
  }

  return (
    <CatalogTable
      label="模型"
      data={catalog.models}
      columns={columns}
      columnWidths={MODEL_COLUMN_WIDTHS}
      filters={[
        { column: 'platform', label: '平台', options: platformOptions, valueOf: (model) => model.platform_id },
        { column: 'kind', label: '类型', options: modelTypes, valueOf: (model) => model.kind },
        { column: 'status', label: '状态', options: statusOptions, valueOf: modelStatus },
      ]}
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
  const providerOptions = Array.from(
    new Map(catalog.platforms.map((platform) => [platform.provider, providerName(platform)])),
    ([value, label]) => ({ value, label }),
  );
  const endpoint = (platform: ModelPlatform) => catalog.can_manage
    ? platform.base_url ?? providers.get(platform.provider)?.default_base_url
    : undefined;
  const columns: ColumnDef<ModelPlatform>[] = [
    { id: 'name', header: '平台', cell: ({ row: { original: platform } }) => <EntryName name={platform.name} /> },
    { id: 'provider', header: '提供商', cell: ({ row }) => <span className="whitespace-nowrap text-[#0F172A]">{providerName(row.original)}</span> },
  ];
  if (catalog.can_manage) {
    columns.push({ id: 'actions', header: '操作', cell: ({ row: { original: platform } }) => (
      <RowActions name={platform.name} onEdit={() => onEdit(platform)} onDelete={() => onDelete(platform)}>
        {platform.provider === 'dashscope' && platform.has_api_key && (
          <Button variant="outline" size="sm" onClick={() => onViewQuotas(platform)}>
            <Gauge aria-hidden="true" className="size-3.5" /> 限流与定价
          </Button>
        )}
        {platform.provider === 'dashscope' && (
          <Button variant="outline" size="sm" disabled={importPending} onClick={() => onImport(platform)}>
            {importPending && importingId === platform.id ? '正在同步…' : '同步百炼模型'}
          </Button>
        )}
      </RowActions>
    ) });
  }

  return (
    <CatalogTable
      label="平台"
      data={catalog.platforms}
      columns={columns}
      columnWidths={PLATFORM_COLUMN_WIDTHS}
      filters={[
        { column: 'provider', label: '提供商', options: providerOptions, valueOf: (platform) => platform.provider },
      ]}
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
