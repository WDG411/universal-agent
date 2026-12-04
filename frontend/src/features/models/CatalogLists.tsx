import type { ReactNode } from 'react';
import type { TableColumnsType } from 'antd';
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

  const platformFilters = Array.from(
    new Map(catalog.models.map((model) => [model.platform_id, platformName(model)])),
    ([value, text]) => ({ text, value }),
  );
  const typeFilters = Object.entries(modelKindLabel).map(([value, text]) => ({ text, value }));
  const statusFilters = Object.entries(modelStatuses).map(([value, { label }]) => ({ text: label, value }));

  const columns: TableColumnsType<ModelEntry> = [
    {
      title: '模型',
      dataIndex: 'display_name',
      key: 'name',
      align: 'center',
      sorter: (a, b) => byName.compare(a.display_name, b.display_name),
      render: (name: string) => (
        <span className="font-mono text-[13px] font-medium text-[#0F172A]">{name}</span>
      ),
    },
    {
      title: '平台',
      key: 'platform',
      width: 150,
      align: 'center',
      filters: platformFilters,
      onFilter: (value, record) => record.platform_id === value,
      render: (_, record) => <span className="text-[13px] text-[#0F172A]">{platformName(record)}</span>,
    },
    {
      title: '类型',
      dataIndex: 'kind',
      key: 'kind',
      width: 130,
      align: 'center',
      filters: typeFilters,
      onFilter: (value, record) => record.kind === value,
      render: (kind: ModelEntry['kind']) => <span className="text-[13px] text-[#475569]">{modelKindLabel[kind]}</span>,
    },
    {
      title: '状态',
      key: 'status',
      width: 120,
      align: 'center',
      filters: statusFilters,
      onFilter: (value, record) => modelStatus(record) === value,
      render: (_, record) => <EntryStatus {...modelStatuses[modelStatus(record)]} />,
    },
  ];

  if (catalog.can_manage) {
    columns.push({
      title: '操作',
      key: 'actions',
      width: 120,
      align: 'center',
      render: (_, model) => (
        <RowActions name={model.display_name} onEdit={() => onEdit(model)} onDelete={() => onDelete(model)} />
      ),
    });
  }

  return (
    <CatalogTable
      label="模型"
      data={catalog.models}
      columns={columns}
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

  const providerFilters = Array.from(
    new Map(catalog.platforms.map((platform) => [platform.provider, providerName(platform)])),
    ([value, text]) => ({ text, value }),
  );

  const columns: TableColumnsType<ModelPlatform> = [
    {
      title: '平台',
      dataIndex: 'name',
      key: 'name',
      align: 'center',
      sorter: (a, b) => byName.compare(a.name, b.name),
      render: (name: string) => <span className="text-[13px] font-medium text-[#0F172A]">{name}</span>,
    },
    {
      title: '提供商',
      key: 'provider',
      width: 220,
      align: 'center',
      filters: providerFilters,
      onFilter: (value, record) => record.provider === value,
      render: (_, record) => <span className="text-[13px] text-[#0F172A]">{providerName(record)}</span>,
    },
  ];

  if (catalog.can_manage) {
    columns.push({
      title: '操作',
      key: 'actions',
      width: 340,
      align: 'center',
      render: (_, platform) => (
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
      ),
    });
  }

  return (
    <CatalogTable
      label="平台"
      data={catalog.platforms}
      columns={columns}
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
