// 设置页管理数据库模型与默认职责。对话输入框的单轮覆盖保留在会话工作区。

import { useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { Cpu, Server, SlidersHorizontal } from 'lucide-react';
import { toast } from 'sonner';
import type { CatalogRole, ModelEntry, ModelPlatform, ModelRoleBinding } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Select } from '@/shared/components/ui/Select';
import {
  catalogReferences, referencedVoiceModelIds, useClearLocalVoiceProfiles, useImportBailian, useModelConsole, useModelConsoleAction,
} from './api';
import { ModelList, PlatformList } from './CatalogLists';
import { CatalogReferenceList } from './CatalogReferenceList';
import { modelRoleGroups } from './labels';
import { ModelEditor } from './ModelEditor';
import { BailianQuotaDialog } from './BailianQuotaDialog';
import { PlatformEditor } from './PlatformEditor';
import { useAutoSelectDefaultRoles } from './useAutoSelectDefaultRoles';
import { VoiceReferenceRecovery } from './VoiceReferenceRecovery';

export type ModelSettingsTab = 'platforms' | 'models' | 'roles';

interface ModelSettingsProps {
  tab: ModelSettingsTab;
  onTabChange: (tab: ModelSettingsTab) => void;
}

const tabTriggerClass =
  'inline-flex cursor-pointer items-center gap-1.5 rounded-full px-3.5 py-1.5 text-xs font-medium text-on-surface-variant transition-all hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary/30 data-[state=active]:bg-surface-container-lowest data-[state=active]:text-primary data-[state=active]:shadow-subtle dark:data-[state=active]:bg-surface-container-high';

const cardClass = 'overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest shadow-subtle dark:bg-surface-container-low';

type Editor =
  | { kind: 'create' }
  | { kind: 'edit' | 'delete'; item: ModelEntry }
  | { kind: 'platform-create' }
  | { kind: 'platform-edit' | 'platform-delete' | 'platform-quotas'; item: ModelPlatform };

function RoleRow({
  role, models, canManage, pending, onSave,
}: {
  role: ModelRoleBinding;
  models: ModelEntry[];
  canManage: boolean;
  pending: boolean;
  onSave: (role: CatalogRole, modelId: string) => void;
}) {
  const candidates = models.filter((model) => model.kind === role.kind && model.enabled);
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 border-b border-outline-variant/60 px-5 py-3.5 last:border-b-0">
      <span className="text-sm font-medium text-on-surface">{role.label}</span>
      <div className="w-full max-w-full sm:w-64">
        <Select
          ariaLabel={role.label}
          value={role.model_id}
          disabled={!canManage || pending || !candidates.length}
          placeholder={candidates.length ? '选择默认模型' : '无此类型模型'}
          options={candidates.map((model) => ({ value: model.id, label: model.display_name }))}
          onValueChange={(value) => onSave(role.role, value)}
        />
      </div>
    </div>
  );
}

export function ModelSettings({ tab, onTabChange }: ModelSettingsProps) {
  const query = useModelConsole();
  useAutoSelectDefaultRoles();
  const action = useModelConsoleAction();
  const bailianImport = useImportBailian();
  const voiceCleanup = useClearLocalVoiceProfiles();
  const dialogPending = action.isPending || voiceCleanup.isPending;
  const [editor, setEditor] = useState<Editor | null>(null);
  const catalog = query.data;
  const models = catalog?.models;
  const error = action.error?.message;
  const modelsToDelete = editor?.kind === 'platform-delete'
    ? models?.filter(({ platform_id }) => platform_id === editor.item.id) ?? []
    : [];

  function open(next: Editor | null) {
    action.reset();
    voiceCleanup.reset();
    setEditor(next);
  }

  function showSaved(message: string) {
    open(null);
    toast.success(message);
  }

  function importBailian(platform: ModelPlatform) {
    bailianImport.mutate(platform.id, {
      onSuccess: ({ added_models: added }) => {
        if (added) toast.success(`已导入 ${added} 个百炼模型`);
        else toast.info('已包含全部可导入的百炼模型');
      },
      onError: (err) => toast.error(err.message),
    });
  }

  const targets = referencedVoiceModelIds(action.error).map((id) => ({
    id, label: models?.find((model) => model.id === id)?.display_name ?? id,
  }));
  const voiceRecovery = catalog?.can_manage && targets.length > 0
    ? <VoiceReferenceRecovery models={targets} cleanup={voiceCleanup} />
    : undefined;
  const references = catalogReferences(action.error);
  const canForceDelete = Boolean(references) || targets.length > 0;
  const deleteFeedback = references
    ? <CatalogReferenceList references={references} />
    : error && <p role="alert" className="mb-3 text-sm text-error">{error}</p>;

  const catalogStatus = !catalog ? (
    query.isPending ? (
      <p role="status" className="rounded-2xl border border-outline-variant bg-surface-container-lowest px-5 py-8 text-center text-sm text-on-surface-variant dark:bg-surface-container-low">
        正在读取模型目录…
      </p>
    ) : query.isError ? (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-error/25 bg-error-container px-4 py-3 text-sm text-on-error-container">
        <span>{query.error.message}</span>
        <Button size="sm" variant="outline" onClick={() => void query.refetch()}>重试</Button>
      </div>
    ) : null
  ) : null;

  return (
    <main className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-background">
      <div className="mx-auto flex min-h-0 w-full max-w-5xl flex-1 flex-col px-3 py-3 sm:px-6 sm:py-5 lg:px-8">
        <Tabs.Root className="flex min-h-0 flex-1 flex-col" value={tab} onValueChange={(value) => onTabChange(value as ModelSettingsTab)}>
          <Tabs.List aria-label="模型控制台分类" className="mb-3 inline-flex shrink-0 flex-wrap gap-1 self-start rounded-full border border-outline-variant/60 bg-surface-container p-1">
            <Tabs.Trigger value="platforms" className={tabTriggerClass}>
              <Server aria-hidden="true" className="size-3.5" />
              平台
            </Tabs.Trigger>
            <Tabs.Trigger value="models" className={tabTriggerClass}>
              <Cpu aria-hidden="true" className="size-3.5" />
              模型
            </Tabs.Trigger>
            <Tabs.Trigger value="roles" className={tabTriggerClass}>
              <SlidersHorizontal aria-hidden="true" className="size-3.5" />
              默认职责
            </Tabs.Trigger>
          </Tabs.List>

          {catalog && !catalog.can_manage && (
            <p className="mb-3 shrink-0 text-xs text-on-surface-variant">当前账号仅可查看配置</p>
          )}
          <Tabs.Content value="platforms" forceMount className="flex min-h-0 flex-1 flex-col focus-visible:outline-none data-[state=inactive]:hidden">
            {catalogStatus ?? (catalog && (
              <PlatformList
                catalog={catalog}
                onCreate={() => open({ kind: 'platform-create' })}
                onEdit={(item) => open({ kind: 'platform-edit', item })}
                onDelete={(item) => open({ kind: 'platform-delete', item })}
                onImport={importBailian}
                onViewQuotas={(item) => open({ kind: 'platform-quotas', item })}
                importPending={bailianImport.isPending}
                importingId={bailianImport.variables}
              />
            ))}
          </Tabs.Content>

          <Tabs.Content value="models" forceMount className="flex min-h-0 flex-1 flex-col focus-visible:outline-none data-[state=inactive]:hidden">
            {catalogStatus ?? (catalog && (
              <ModelList
                catalog={catalog}
                onCreate={() => open({ kind: 'create' })}
                onCreatePlatform={() => open({ kind: 'platform-create' })}
                onEdit={(item) => open({ kind: 'edit', item })}
                onDelete={(item) => open({ kind: 'delete', item })}
              />
            ))}
          </Tabs.Content>

          <Tabs.Content value="roles" className="min-h-0 flex-1 space-y-4 overflow-y-auto focus-visible:outline-none">
            {catalogStatus ?? (catalog && (catalog.models.length === 0 ? (
              <div className={`${cardClass} flex items-center justify-between gap-3 px-5 py-4`}>
                <p className="text-sm text-on-surface-variant">添加模型后可设置默认职责</p>
                <Button size="sm" variant="outline" onClick={() => onTabChange('models')}>模型</Button>
              </div>
            ) : modelRoleGroups.map(({ id, label }) => {
              const roles = catalog.roles.filter((role) => role.group === id);
              if (!roles.length) return null;
              return (
                <section key={id} className={cardClass}>
                  <h2 className="border-b border-outline-variant bg-surface-container-low/80 px-5 py-3 text-xs font-semibold tracking-wide text-on-surface-variant dark:bg-surface-container">
                    {label}
                  </h2>
                  {roles.map((role) => (
                    <RoleRow
                      key={role.role}
                      role={role}
                      models={catalog.models}
                      canManage={catalog.can_manage}
                      pending={action.isPending}
                      onSave={(roleId, modelId) => action.mutate({ kind: 'role', body: { role: roleId, model_id: modelId } }, {
                        onError: (err) => toast.error(err.message),
                      })}
                    />
                  ))}
                </section>
              );
            })))}
          </Tabs.Content>
        </Tabs.Root>
      </div>

      <DialogRoot open={editor !== null} onOpenChange={(next) => { if (!next && !dialogPending) open(null); }}>
        {editor?.kind === 'delete' && (
          <DialogContent title="删除模型" description={`删除「${editor.item.display_name}」？`} className="max-h-[90dvh] overflow-y-auto">
            {deleteFeedback}
            {voiceRecovery}
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={dialogPending} onClick={() => open(null)}>取消</Button>
              <Button variant="danger" disabled={dialogPending} onClick={() => {
                action.mutate(
                  { kind: 'delete', body: { id: editor.item.id, force: canForceDelete } },
                  { onSuccess: () => showSaved('已删除模型') },
                );
              }}>{action.isPending ? '正在删除…' : canForceDelete ? '仍然删除' : '删除'}</Button>
            </div>
          </DialogContent>
        )}
        {(editor?.kind === 'create' || editor?.kind === 'edit') && catalog && (
          <ModelEditor
            key={editor.kind === 'edit' ? editor.item.id : 'create'}
            entry={editor.kind === 'edit' ? editor.item : undefined}
            providers={catalog.providers}
            platforms={catalog.platforms}
            pending={dialogPending}
            error={error}
            errorAction={voiceRecovery}
            onCancel={() => open(null)}
            onCreate={(body) => action.mutate({ kind: 'create', body }, { onSuccess: () => showSaved('已新增模型') })}
            onUpdate={(body) => action.mutate({ kind: 'update', body }, { onSuccess: (result) => {
              showSaved(result.reindex_documents ? `已保存，${result.reindex_documents} 份文档已排队重建向量索引` : '已保存模型');
            } })}
          />
        )}
        {editor?.kind === 'platform-delete' && (
          <DialogContent
            title="删除平台"
            description={modelsToDelete.length ? `将删除「${editor.item.name}」和下列模型` : `删除「${editor.item.name}」？`}
            className="max-h-[90dvh] overflow-y-auto"
          >
            {modelsToDelete.length > 0 && (
              <ul
                aria-label="关联模型"
                tabIndex={0}
                className="mb-4 max-h-48 divide-y divide-outline-variant/60 overflow-y-auto overscroll-contain rounded-xl border border-outline-variant bg-surface-container-low focus-visible:outline-2 focus-visible:outline-primary"
              >
                {modelsToDelete.map((model) => (
                  <li key={model.id} className="px-3 py-2 text-sm text-on-surface">
                    <div className="break-all">{model.display_name}</div>
                    {model.display_name !== model.upstream_name && (
                      <div className="mt-0.5 break-all font-mono text-xs text-on-surface-variant">{model.upstream_name}</div>
                    )}
                  </li>
                ))}
              </ul>
            )}
            {deleteFeedback}
            {voiceRecovery}
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={dialogPending} onClick={() => open(null)}>取消</Button>
              <Button variant="danger" disabled={dialogPending} onClick={() => {
                action.mutate(
                  {
                    kind: 'platform-delete',
                    body: { id: editor.item.id, model_ids: modelsToDelete.map(({ id }) => id), force: canForceDelete },
                  },
                  { onSuccess: () => showSaved(modelsToDelete.length ? '已删除平台及关联模型' : '已删除平台') },
                );
              }}>{action.isPending ? '正在删除…' : canForceDelete ? '仍然删除' : '删除'}</Button>
            </div>
          </DialogContent>
        )}
        {(editor?.kind === 'platform-create' || editor?.kind === 'platform-edit') && catalog && (
          <PlatformEditor
            key={editor.kind === 'platform-edit' ? editor.item.id : 'platform-create'}
            platform={editor.kind === 'platform-edit' ? editor.item : undefined}
            providers={catalog.providers}
            pending={dialogPending}
            error={error}
            errorAction={voiceRecovery}
            onCancel={() => open(null)}
            onCreate={(body) => action.mutate({ kind: 'platform-create', body }, { onSuccess: () => showSaved('已新增平台') })}
            onUpdate={(body) => action.mutate({ kind: 'platform-update', body }, { onSuccess: (result) => {
              showSaved(result.reindex_documents ? `已保存平台，${result.reindex_documents} 份文档已排队重建向量索引` : '已保存平台');
            } })}
          />
        )}
        {editor?.kind === 'platform-quotas' && (
          <BailianQuotaDialog platform={editor.item} onClose={() => open(null)} />
        )}
      </DialogRoot>
    </main>
  );
}
