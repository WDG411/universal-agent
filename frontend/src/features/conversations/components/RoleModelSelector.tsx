// 按职责展示后端候选模型。用户选择由工作区带入下一次执行请求，悬浮与选中态统一使用暖陶土主题。

import { Link, useLocation } from 'react-router-dom';
import { useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { ArrowLeft, Check, ChevronDown, ChevronRight, Search, SlidersHorizontal } from 'lucide-react';
import { ModelCatalogContractError, useModelCatalog } from '@/features/models/api';
import { modelRoleGroups } from '@/features/models/labels';
import type { ModelRole, ModelRoleOptions, ModelSelections } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';

interface RoleModelSelectorProps {
  models: ModelSelections;
  attachedEmbeddingModels: string[];
  embeddingConflict: boolean;
  inProgress: boolean;
  disabled: boolean;
  onChange: (role: ModelRole, model: string) => void;
}

const rowClass =
  'group flex w-full cursor-pointer items-center gap-2 rounded-lg px-2.5 py-2 text-left text-on-surface transition-colors outline-none hover:bg-primary/10 hover:text-primary focus-visible:ring-2 focus-visible:ring-primary/30 disabled:cursor-not-allowed disabled:opacity-45';

function defaultLabel(option: ModelRoleOptions, labelFor: (id: string) => string) {
  if (option.kind === 'embedding') return '按索引匹配';
  if (option.kind === 'rerank') return '跟随知识库';
  return option.default_model ? labelFor(option.default_model) : '选择模型';
}

export function RoleModelSelector({
  models, attachedEmbeddingModels, embeddingConflict, inProgress, onChange,
  disabled,
}: RoleModelSelectorProps) {
  const catalog = useModelCatalog();
  const [activeRole, setActiveRole] = useState<ModelRole>();
  const [query, setQuery] = useState('');
  const location = useLocation();
  const roles = catalog.data?.role_options.filter((role) => role.models.length > 0) ?? [];
  const labelFor = (id: string) => catalog.data?.model_labels?.[id] ?? '未命名模型';
  const active = roles.find((role) => role.role === activeRole);
  const selected = active && models[active.role];
  const normalizedQuery = query.trim().toLowerCase();
  const filteredModels = active
    ? (normalizedQuery
      ? active.models.filter((id) => labelFor(id).toLowerCase().includes(normalizedQuery))
      : active.models)
    : [];

  function selectRole(role: ModelRole | undefined) {
    setActiveRole(role);
    setQuery('');
  }

  return (
    <Popover.Root onOpenChange={(open) => { if (!open) selectRole(undefined); }}>
      <Popover.Trigger asChild>
        <button
          type="button"
          title="模型配置"
          aria-label="模型配置"
          className="inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-full text-xs font-medium text-on-surface-variant transition-colors outline-none hover:bg-surface-container hover:text-on-surface focus-visible:ring-2 focus-visible:ring-primary/30 sm:w-auto sm:gap-1.5 sm:px-2.5"
        >
          <SlidersHorizontal className="size-4 sm:size-3.5" />
          <span className="hidden sm:inline">模型配置</span>
          <ChevronDown className="hidden h-3 w-3 text-on-surface-variant/70 sm:inline" />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          aria-label="按职责配置模型"
          side="top"
          align="end"
          sideOffset={8}
          className="z-50 flex w-max max-w-[calc(100vw-1rem)] flex-col overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest p-1.5 text-xs shadow-float outline-none [max-height:min(28rem,var(--radix-popover-content-available-height))] dark:bg-surface-container-low"
        >
          {inProgress && <p className="shrink-0 px-2.5 pt-1.5 pb-1 text-on-surface-variant">变更将在下一条消息生效</p>}
          {catalog.isPending && <p role="status" className="p-2.5 text-on-surface-variant">正在加载模型…</p>}
          {!catalog.isPending && !roles.length && (
            <div className="flex items-center gap-3 p-2.5">
              <span role="status" className="max-w-64 text-on-surface-variant">
                {catalog.error instanceof ModelCatalogContractError
                  ? catalog.error.message
                  : catalog.isError ? '模型列表加载失败' : '暂无模型'}
              </span>
              {catalog.isError ? (
                <button type="button" className="cursor-pointer font-medium text-primary hover:underline" onClick={() => void catalog.refetch()}>重试</button>
              ) : (
                <Link to="/settings/models?tab=models" state={{ returnTo: location.pathname }} className="font-medium text-primary hover:underline">
                  模型控制台
                </Link>
              )}
            </div>
          )}
          {roles.length > 0 && (
            <div className="flex min-h-0 flex-1">
              <div className={cn('w-64 max-w-full shrink-0 overflow-y-auto overscroll-contain', active && 'hidden sm:block sm:pr-1')}>
                {modelRoleGroups.map(({ id, label }) => {
                  const options = roles.filter((role) => role.group === id);
                  if (!options.length) return null;
                  return (
                    <section key={id} aria-label={label} className="border-t border-outline-variant/60 pt-1 first:border-t-0 first:pt-0">
                      <h3 className="px-2.5 py-1.5 font-medium text-on-surface-variant">{label}</h3>
                      {options.map((role) => {
                        const isActiveRole = activeRole === role.role;
                        return (
                          <button
                            key={role.role}
                            type="button"
                            aria-pressed={isActiveRole}
                            className={cn(rowClass, isActiveRole && 'bg-primary/12 font-semibold text-primary')}
                            onClick={() => selectRole(role.role)}
                          >
                            <span
                              className={cn(
                                'shrink-0 font-medium transition-colors',
                                isActiveRole ? 'text-primary' : 'text-on-surface group-hover:text-primary',
                              )}
                            >
                              {role.label}
                            </span>
                            <span
                              className={cn(
                                'ml-auto truncate transition-colors',
                                isActiveRole ? 'text-primary/85' : 'text-on-surface-variant group-hover:text-primary/85',
                              )}
                            >
                              {models[role.role] ? labelFor(models[role.role]!) : defaultLabel(role, labelFor)}
                            </span>
                            <ChevronRight
                              className={cn(
                                'h-3 w-3 shrink-0 transition-colors',
                                isActiveRole ? 'text-primary' : 'text-on-surface-variant/60 group-hover:text-primary',
                              )}
                            />
                          </button>
                        );
                      })}
                    </section>
                  );
                })}
              </div>
              {active && (
                <div className="flex min-h-0 w-64 max-w-full shrink-0 flex-col sm:ml-1.5 sm:border-l sm:border-outline-variant/60 sm:pl-1.5">
                  <div className="shrink-0">
                    <h3 className="hidden px-2.5 py-1.5 font-medium text-on-surface-variant sm:block">{active.label}</h3>
                    <button type="button" className={cn(rowClass, 'sm:hidden')} onClick={() => selectRole(undefined)}>
                      <ArrowLeft className="h-3.5 w-3.5" />
                      {active.label}
                    </button>
                    {active.models.length > 8 && (
                      <div className="relative mb-1 px-1">
                        <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-on-surface-variant" />
                        <input
                          type="search"
                          value={query}
                          onChange={(e) => setQuery(e.target.value)}
                          placeholder="搜索模型…"
                          aria-label="搜索候选模型"
                          className="w-full rounded-lg border border-outline-variant bg-surface-container-low py-1.5 pr-2 pl-7 text-xs text-on-surface outline-none placeholder:text-on-surface-variant/65 focus:border-primary focus:bg-surface-container-lowest focus:ring-2 focus:ring-primary/15 dark:bg-surface-container"
                        />
                      </div>
                    )}
                  </div>
                  <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
                    {filteredModels.length === 0 ? (
                      <p className="px-2.5 py-4 text-center text-on-surface-variant">无匹配模型</p>
                    ) : (
                      filteredModels.map((model) => {
                        const incompatible = active.kind === 'embedding' &&
                          attachedEmbeddingModels.some((attached) => attached !== model);
                        const isSelected = selected === model;
                        return (
                          <button
                            key={model}
                            type="button"
                            aria-pressed={isSelected}
                            disabled={disabled || incompatible}
                            className={cn(rowClass, isSelected && 'bg-primary/12 font-semibold text-primary')}
                            onClick={() => { if (!isSelected) onChange(active.role, model); }}
                          >
                            <span className="min-w-0 flex-1 truncate" title={labelFor(model)}>{labelFor(model)}</span>
                            {isSelected && <Check className="h-3.5 w-3.5 shrink-0 text-primary" />}
                          </button>
                        );
                      })
                    )}
                  </div>
                  {active.kind === 'embedding' && (
                    <p className="shrink-0 border-t border-outline-variant/60 px-2.5 pt-1.5 pb-1 leading-relaxed text-on-surface-variant">
                      {embeddingConflict && '已选模型与挂载索引不兼容，此会话按索引匹配'}
                      {!embeddingConflict && (attachedEmbeddingModels.length
                        ? '只能选与全部挂载索引兼容的模型'
                        : '指定模型后，仅检索使用该模型的知识库')}
                    </p>
                  )}
                  {active.kind === 'rerank' && (
                    <p className="shrink-0 border-t border-outline-variant/60 px-2.5 pt-1.5 pb-1 text-on-surface-variant">知识库启用重排时使用</p>
                  )}
                </div>
              )}
            </div>
          )}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
