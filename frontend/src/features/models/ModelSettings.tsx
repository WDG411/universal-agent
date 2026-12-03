// 设置页管理数据库模型与默认职责。对话输入框的单轮覆盖保留在会话工作区。

import { useMemo, useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';
import { Boxes, Cpu, Pencil, Plus, Search, Server, SlidersHorizontal, Trash2 } from 'lucide-react';
import type { CatalogRole, ModelEntry, ModelPlatform, ModelRoleBinding } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import {
  referencedVoiceModelIds, useClearLocalVoiceProfiles, useImportBailianSpeech, useModelConsole, useModelConsoleAction,
} from './api';
import { modelKindLabel, modelRoleGroups } from './labels';
import { ModelEditor } from './ModelEditor';
import { PlatformEditor } from './PlatformEditor';
import { VoiceReferenceRecovery } from './VoiceReferenceRecovery';

export type ModelSettingsTab = 'platforms' | 'models' | 'roles';

interface ModelSettingsProps {
  tab: ModelSettingsTab;
  onTabChange: (tab: ModelSettingsTab) => void;
}

const tabTriggerClass =
  'inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-sm text-slate-600 transition-all hover:text-slate-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/35 data-[state=active]:bg-white data-[state=active]:font-medium data-[state=active]:text-blue-700 data-[state=active]:shadow-[0_1px_3px_rgba(15,23,42,0.08)]';

const cardClass = 'overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]';

type Editor =
  | { kind: 'create' }
  | { kind: 'edit' | 'delete'; item: ModelEntry }
  | { kind: 'platform-create' }
  | { kind: 'platform-edit' | 'platform-delete'; item: ModelPlatform };

function RoleRow({
  role, models, canManage, pending, onSave,
}: {
  role: ModelRoleBinding;
  models: ModelEntry[];
  canManage: boolean;
  pending: boolean;
  onSave: (role: CatalogRole, modelId: string) => void;
}) {
  // 保留当前绑定以便展示缺凭证的情况，但下拉只允许切到同模态的可用模型。
  const candidates = models.filter((model) => model.kind === role.kind && (model.available || model.id === role.model_id));
  return (
    <label className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-100 px-5 py-3.5 last:border-b-0">
      <span className="text-sm font-medium text-slate-800">{role.label}</span>
      <select
        className="h-9 w-full max-w-full rounded-lg border border-slate-200 bg-white px-2.5 text-sm text-slate-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/35 disabled:bg-slate-50 disabled:text-slate-500 sm:w-64"
        value={role.model_id}
        disabled={!canManage || pending}
        onChange={(event) => onSave(role.role, event.target.value)}
      >
        {candidates.map((model) => (
          <option key={model.id} value={model.id} disabled={!model.available}>
            {model.display_name}{model.available ? '' : ' · 不可用'}
          </option>
        ))}
      </select>
    </label>
  );
}

export function ModelSettings({ tab, onTabChange }: ModelSettingsProps) {
  const query = useModelConsole();
  const action = useModelConsoleAction();
  const speechImport = useImportBailianSpeech();
  const voiceCleanup = useClearLocalVoiceProfiles();
  const dialogPending = action.isPending || voiceCleanup.isPending;
  const [editor, setEditor] = useState<Editor | null>(null);
  const [search, setSearch] = useState('');
  const [notice, setNotice] = useState('');
  const catalog = query.data;
  const models = catalog?.models;
  const platforms = catalog?.platforms;
  const error = action.error?.message;

  const platformsById = useMemo(() => new Map<string, ModelPlatform>(
    platforms?.map((platform) => [platform.id, platform]),
  ), [platforms]);

  const modelCountByPlatform = useMemo(() => {
    const counts = new Map<string, number>();
    for (const model of models ?? []) {
      counts.set(model.platform_id, (counts.get(model.platform_id) ?? 0) + 1);
    }
    return counts;
  }, [models]);

  const filtered = useMemo(() => {
    const needle = search.trim().toLocaleLowerCase();
    return (models ?? []).filter((model) => [
      model.display_name, model.upstream_name, platformsById.get(model.platform_id)?.name, modelKindLabel[model.kind],
    ].join(' ').toLocaleLowerCase().includes(needle));
  }, [models, platformsById, search]);

  function open(next: Editor | null) {
    action.reset();
    voiceCleanup.reset();
    if (next) setNotice('');
    setEditor(next);
  }

  function showSaved(message: string) {
    setNotice(message);
    open(null);
  }

  const targets = referencedVoiceModelIds(action.error).map((id) => ({
    id, label: models?.find((model) => model.id === id)?.display_name ?? id,
  }));
  const voiceRecovery = catalog?.can_manage && targets.length > 0
    ? <VoiceReferenceRecovery models={targets} cleanup={voiceCleanup} />
    : undefined;

  const catalogStatus = !catalog ? (
    query.isPending ? (
      <p role="status" className="rounded-xl border border-slate-200/80 bg-white px-5 py-8 text-center text-sm text-slate-500">
        正在读取模型目录…
      </p>
    ) : query.isError ? (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{query.error.message}</span>
        <Button size="sm" variant="outline" onClick={() => void query.refetch()}>重试</Button>
      </div>
    ) : null
  ) : null;

  return (
    <main className="min-h-0 min-w-0 flex-1 overflow-y-auto bg-[#f8fafc]">
      <div className="mx-auto max-w-5xl px-5 py-8 sm:px-10 sm:py-10">
        <header className="mb-6 flex items-center gap-3.5">
          <div
            aria-hidden="true"
            className="grid h-10 w-10 shrink-0 place-items-center rounded-xl border border-blue-200/80 bg-blue-50/80 text-blue-600 shadow-[0_2px_8px_rgba(37,99,235,0.08)]"
          >
            <Boxes className="h-5 w-5" />
          </div>
          <div className="min-w-0">
            <h1 className="text-xl font-semibold tracking-tight text-slate-950">模型控制台</h1>
            <p className="text-xs text-slate-500">管理模型平台连接、可用模型清单与全局默认职责</p>
          </div>
        </header>

        {notice && (
          <p role="status" className="mb-4 rounded-xl border border-emerald-200/80 bg-emerald-50 px-4 py-2.5 text-sm text-emerald-800">
            {notice}
          </p>
        )}

        <Tabs.Root value={tab} onValueChange={(value) => onTabChange(value as ModelSettingsTab)}>
          <Tabs.List aria-label="模型控制台分类" className="mb-6 inline-flex flex-wrap gap-1 rounded-xl border border-slate-200/80 bg-slate-100/90 p-1">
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
            <p className="mb-4 text-xs text-slate-500">当前账号可查看配置，只有管理员可修改全局平台、模型与默认职责。</p>
          )}
          {error && !editor && (
            <p role="alert" className="mb-4 rounded-xl border border-red-200 bg-red-50 px-4 py-2.5 text-sm text-red-700">{error}</p>
          )}

          <Tabs.Content value="platforms" className="focus-visible:outline-none">
            {catalogStatus ?? (catalog && (
              <>
                <div className="mb-3.5 flex flex-wrap items-center justify-between gap-3">
                  <h2 className="text-sm font-semibold text-slate-900">平台连接</h2>
                  {catalog.can_manage && (
                    <Button size="sm" onClick={() => open({ kind: 'platform-create' })}>
                      <Plus aria-hidden="true" className="size-3.5" /> 新增平台
                    </Button>
                  )}
                </div>
                {speechImport.error && (
                  <p role="alert" className="mb-3.5 rounded-xl border border-red-200 bg-red-50 px-4 py-2.5 text-sm text-red-700">
                    {speechImport.error.message}
                  </p>
                )}
                <div className={cardClass}>
                  {catalog.platforms.map((platform) => {
                    const adapter = catalog.providers.find((item) => item.name === platform.provider);
                    const modelCount = modelCountByPlatform.get(platform.id) ?? 0;
                    const endpoint = platform.base_url ?? adapter?.default_base_url;
                    const authBadge = platform.has_api_key
                      ? { label: '已保存 API Key', className: 'bg-emerald-50 text-emerald-700' }
                      : platform.available
                        ? { label: '默认认证', className: 'bg-slate-100 text-slate-600' }
                        : { label: '待配置密钥', className: 'bg-amber-50 text-amber-800' };
                    return (
                      <div key={platform.id} className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-100 px-5 py-4 transition-colors last:border-b-0 hover:bg-slate-50/60">
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-sm font-medium text-slate-900">{platform.name}</span>
                            {adapter?.label && (
                              <span className="rounded-full bg-slate-100 px-2 py-0.5 text-xs text-slate-600">{adapter.label}</span>
                            )}
                            <span className={cn('rounded-full px-2 py-0.5 text-xs', authBadge.className)}>{authBadge.label}</span>
                          </div>
                          {catalog.can_manage && endpoint && (
                            <p className="mt-1 break-all font-mono text-xs text-slate-500">{endpoint}</p>
                          )}
                          <p className="mt-1 text-xs text-slate-500">{modelCount} 个关联模型</p>
                        </div>
                        {catalog.can_manage && (
                          <div className="flex shrink-0 items-center gap-0.5">
                            {platform.provider === 'dashscope' && (
                              <Button
                                variant="outline"
                                size="sm"
                                disabled={speechImport.isPending}
                                onClick={() => {
                                  setNotice('');
                                  speechImport.mutate(platform.id, { onSuccess: ({ added_models: added }) => {
                                    setNotice(added ? `已为 ${platform.name} 导入 ${added} 个语音模型。` : `${platform.name} 已包含全部预设语音模型。`);
                                  } });
                                }}
                              >
                                {speechImport.isPending && speechImport.variables === platform.id ? '正在导入…' : '导入百炼语音模型'}
                              </Button>
                            )}
                            <Button variant="ghost" size="icon" aria-label={`编辑平台 ${platform.name}`} onClick={() => open({ kind: 'platform-edit', item: platform })}>
                              <Pencil aria-hidden="true" className="size-4" />
                            </Button>
                            <Button variant="ghost" size="icon" className="hover:text-red-700" aria-label={`删除平台 ${platform.name}`} onClick={() => open({ kind: 'platform-delete', item: platform })}>
                              <Trash2 aria-hidden="true" className="size-4" />
                            </Button>
                          </div>
                        )}
                      </div>
                    );
                  })}
                  {!catalog.platforms.length && (
                    <p className="px-5 py-8 text-center text-sm text-slate-500">暂无平台连接</p>
                  )}
                </div>
              </>
            ))}
          </Tabs.Content>

          <Tabs.Content value="models" className="focus-visible:outline-none">
            {catalogStatus ?? (catalog && (
              <>
                <div className="mb-3.5 flex flex-wrap items-center justify-between gap-3">
                  <label className="relative block w-full max-w-72">
                    <Search aria-hidden="true" className="pointer-events-none absolute top-2.5 left-3 size-4 text-slate-400" />
                    <Input
                      className="pl-9"
                      aria-label="搜索模型或平台"
                      placeholder="搜索模型、平台或类型"
                      value={search}
                      onChange={(event) => setSearch(event.target.value)}
                    />
                  </label>
                  {catalog.can_manage && (
                    <Button size="sm" disabled={!catalog.platforms.length} onClick={() => open({ kind: 'create' })}>
                      <Plus aria-hidden="true" className="size-3.5" /> 新增模型
                    </Button>
                  )}
                </div>
                <div className={cn(cardClass, 'overflow-x-auto')}>
                  <table className="w-full min-w-[560px] border-collapse text-left text-sm">
                    <thead className="bg-slate-50/90 text-xs font-medium text-slate-500">
                      <tr>
                        <th className="px-5 py-3">模型</th>
                        <th className="px-3 py-3">平台</th>
                        <th className="px-3 py-3">类型</th>
                        <th className="px-3 py-3">状态</th>
                        {catalog.can_manage && <th className="px-5 py-3 text-right">操作</th>}
                      </tr>
                    </thead>
                    <tbody>
                      {filtered.map((model) => (
                        <tr key={model.id} className="border-t border-slate-100 transition-colors hover:bg-slate-50/60">
                          <td className="px-5 py-3">
                            <div className="font-medium text-slate-900">{model.display_name}</div>
                            {model.display_name !== model.upstream_name && (
                              <div className="mt-0.5 font-mono text-xs text-slate-500">{model.upstream_name}</div>
                            )}
                          </td>
                          <td className="px-3 py-3 text-slate-600">{platformsById.get(model.platform_id)?.name ?? '—'}</td>
                          <td className="px-3 py-3 whitespace-nowrap">
                            <span className="rounded-md bg-slate-100 px-2 py-0.5 text-xs text-slate-700">
                              {modelKindLabel[model.kind]}
                            </span>
                          </td>
                          <td className="px-3 py-3 whitespace-nowrap">
                            <span
                              className={cn(
                                'rounded-full px-2.5 py-0.5 text-xs font-medium',
                                model.available
                                  ? 'bg-emerald-50 text-emerald-700'
                                  : model.enabled
                                    ? 'bg-amber-50 text-amber-800'
                                    : 'bg-slate-100 text-slate-500',
                              )}
                            >
                              {model.available ? '可用' : model.enabled ? '缺少凭证' : '已停用'}
                            </span>
                          </td>
                          {catalog.can_manage && (
                            <td className="px-5 py-3 text-right whitespace-nowrap">
                              <Button variant="ghost" size="icon" aria-label={`编辑 ${model.display_name}`} onClick={() => open({ kind: 'edit', item: model })}>
                                <Pencil aria-hidden="true" className="size-4" />
                              </Button>
                              <Button variant="ghost" size="icon" className="hover:text-red-700" aria-label={`删除 ${model.display_name}`} onClick={() => open({ kind: 'delete', item: model })}>
                                <Trash2 aria-hidden="true" className="size-4" />
                              </Button>
                            </td>
                          )}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                  {filtered.length === 0 && (
                    <p className="px-5 py-8 text-center text-sm text-slate-500">{search.trim() ? '没有匹配的模型' : '暂无模型'}</p>
                  )}
                </div>
              </>
            ))}
          </Tabs.Content>

          <Tabs.Content value="roles" className="space-y-4 focus-visible:outline-none">
            {catalogStatus ?? (catalog && modelRoleGroups.map(({ id, label }) => {
              const roles = catalog.roles.filter((role) => role.group === id);
              if (!roles.length) return null;
              return (
                <section key={id} className={cardClass}>
                  <h2 className="border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs font-semibold tracking-wide text-slate-600">
                    {label}
                  </h2>
                  {roles.map((role) => (
                    <RoleRow
                      key={role.role}
                      role={role}
                      models={catalog.models}
                      canManage={catalog.can_manage}
                      pending={action.isPending}
                      onSave={(roleId, modelId) => action.mutate({ kind: 'role', body: { role: roleId, model_id: modelId } })}
                    />
                  ))}
                </section>
              );
            }))}
          </Tabs.Content>

        </Tabs.Root>
      </div>

      <DialogRoot open={editor !== null} onOpenChange={(next) => { if (!next && !dialogPending) open(null); }}>
        {editor?.kind === 'delete' && (
          <DialogContent title="删除模型" description={`删除「${editor.item.display_name}」？`}>
            {error && <p role="alert" className="mb-3 text-sm text-red-700">{error}</p>}
            {voiceRecovery}
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={dialogPending} onClick={() => open(null)}>取消</Button>
              <Button variant="danger" disabled={dialogPending} onClick={() => {
                action.mutate({ kind: 'delete', body: { id: editor.item.id } }, { onSuccess: () => open(null) });
              }}>删除</Button>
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
            onCreate={(body) => action.mutate({ kind: 'create', body }, { onSuccess: () => showSaved('已新增模型。') })}
            onUpdate={(body) => action.mutate({ kind: 'update', body }, { onSuccess: (result) => {
              showSaved(result.reindex_documents ? `已保存，${result.reindex_documents} 份文档已排队重建向量索引。` : '已保存模型。');
            } })}
          />
        )}
        {editor?.kind === 'platform-delete' && (
          <DialogContent title="删除平台" description={`删除「${editor.item.name}」？如仍有关联模型，请先把模型移到其他平台。`}>
            {error && <p role="alert" className="mb-3 text-sm text-red-700">{error}</p>}
            <div className="flex justify-end gap-2">
              <Button variant="outline" disabled={dialogPending} onClick={() => open(null)}>取消</Button>
              <Button variant="danger" disabled={dialogPending} onClick={() => {
                action.mutate({ kind: 'platform-delete', body: { id: editor.item.id } }, { onSuccess: () => open(null) });
              }}>删除</Button>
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
            onCreate={(body) => action.mutate({ kind: 'platform-create', body }, { onSuccess: () => showSaved('已新增平台。') })}
            onUpdate={(body) => action.mutate({ kind: 'platform-update', body }, { onSuccess: (result) => {
              showSaved(result.reindex_documents ? `已保存平台，${result.reindex_documents} 份文档已排队重建向量索引。` : '已保存平台。');
            } })}
          />
        )}
      </DialogRoot>
    </main>
  );
}
