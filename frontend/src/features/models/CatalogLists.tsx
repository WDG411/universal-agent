import type { ReactNode } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { Pencil, Plus, Trash2 } from 'lucide-react';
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
    <div className="flex items-center justify-end gap-1">
      {children}
      <Button variant="ghost" size="icon" aria-label={`编辑 ${name}`} onClick={onEdit}>
        <Pencil aria-hidden="true" className="size-4" />
      </Button>
      <Button variant="ghost" size="icon" className="hover:text-red-700" aria-label={`删除 ${name}`} onClick={onDelete}>
        <Trash2 aria-hidden="true" className="size-4" />
      </Button>
    </div>
  );
}

function EntryName({ name, detail }: { name: string; detail?: string }) {
  return (
    <div className="min-w-44">
      <div className="break-words font-medium text-slate-900">{name}</div>
      {detail && detail !== name && (
        <div className="mt-0.5 max-w-80 truncate font-mono text-xs text-slate-500" title={detail}>{detail}</div>
      )}
    </div>
  );
}

function EntryStatus({ label, color }: { label: string; color: string }) {
  return (
    <span className="inline-flex items-center gap-1.5 text-xs whitespace-nowrap text-slate-600">
      <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', color)} />
      {label}
    </span>
  );
}

export function ModelList({ catalog, onCreate, onEdit, onDelete }: ListActions<ModelEntry> & {
  catalog: ModelConsoleResponse;
}) {
  const platformNames = new Map(catalog.platforms.map(({ id, name }) => [id, name]));
  const platformName = (model: ModelEntry) => platformNames.get(model.platform_id) ?? '未知平台';
  const columns: ColumnDef<ModelEntry>[] = [
    { id: 'name', header: '模型', cell: ({ row: { original: model } }) => <EntryName name={model.display_name} detail={model.upstream_name} /> },
    { id: 'platform', header: '平台', cell: ({ row }) => platformName(row.original) },
    { id: 'kind', header: '类型', cell: ({ row }) => modelKindLabel[row.original.kind] },
    { id: 'status', header: '状态', cell: ({ row: { original: model } }) => {
      if (model.available) return <EntryStatus label="可用" color="bg-emerald-500" />;
      if (model.enabled) return <EntryStatus label="缺少凭证" color="bg-amber-500" />;
      return <EntryStatus label="已停用" color="bg-slate-400" />;
    } },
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
      groupings={[
        { column: 'kind', label: '按类型分组', group: (model) => ({ id: model.kind, label: modelKindLabel[model.kind] }) },
        { column: 'platform', label: '按平台分组', group: (model) => ({ id: model.platform_id, label: platformName(model) }) },
      ]}
      nameOf={(model) => model.display_name}
      searchText={(model) => [model.display_name, model.upstream_name, platformName(model), modelKindLabel[model.kind]].join(' ')}
      searchPlaceholder="搜索模型、平台或类型"
      action={catalog.can_manage && (
        <Button size="sm" disabled={!catalog.platforms.length} onClick={onCreate}>
          <Plus aria-hidden="true" className="size-3.5" /> 新增模型
        </Button>
      )}
    />
  );
}

export function PlatformList({ catalog, onCreate, onEdit, onDelete, onImport, importPending, importingId }: ListActions<ModelPlatform> & {
  catalog: ModelConsoleResponse;
  onImport: (platform: ModelPlatform) => void;
  importPending: boolean;
  importingId?: string;
}) {
  const providers = new Map(catalog.providers.map((provider) => [provider.name, provider]));
  const providerName = (platform: ModelPlatform) => providers.get(platform.provider)?.label ?? platform.provider;
  const endpoint = (platform: ModelPlatform) => catalog.can_manage
    ? platform.base_url ?? providers.get(platform.provider)?.default_base_url
    : undefined;
  const columns: ColumnDef<ModelPlatform>[] = [
    { id: 'name', header: '平台', cell: ({ row: { original: platform } }) => (
      <EntryName name={platform.name} detail={endpoint(platform)} />
    ) },
    { id: 'provider', header: '提供商', cell: ({ row }) => providerName(row.original) },
  ];
  if (catalog.platforms.some((platform) => !platform.available)) {
    columns.push({ id: 'status', header: '状态', cell: ({ row }) => (
      !row.original.available && <EntryStatus label="缺少凭证" color="bg-amber-500" />
    ) });
  }
  if (catalog.can_manage) {
    columns.push({ id: 'actions', header: '操作', cell: ({ row: { original: platform } }) => (
      <RowActions name={platform.name} onEdit={() => onEdit(platform)} onDelete={() => onDelete(platform)}>
        {platform.provider === 'dashscope' && (
          <Button variant="outline" size="sm" disabled={importPending} onClick={() => onImport(platform)}>
            {importPending && importingId === platform.id ? '正在导入…' : '导入百炼语音模型'}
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
      groupings={[
        { column: 'provider', label: '按提供商分组', group: (platform) => ({ id: platform.provider, label: providerName(platform) }) },
      ]}
      nameOf={(platform) => platform.name}
      searchText={(platform) => [platform.name, providerName(platform), endpoint(platform)].join(' ')}
      searchPlaceholder={catalog.can_manage ? '搜索平台、提供商或地址' : '搜索平台或提供商'}
      action={catalog.can_manage && (
        <Button size="sm" onClick={onCreate}>
          <Plus aria-hidden="true" className="size-3.5" /> 新增平台
        </Button>
      )}
    />
  );
}
