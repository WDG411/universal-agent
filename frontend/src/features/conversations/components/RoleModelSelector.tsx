// 按职责展示后端候选模型。用户选择由工作区带入下一次执行请求，悬浮与选中态统一使用品牌蓝主题。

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
  'group flex w-full cursor-pointer items-center gap-2 rounded-lg px-2.5 py-2 text-left text-slate-800 transition-colors outline-none hover:bg-[#EFF6FF] hover:text-[#1D4ED8] focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30 disabled:cursor-not-allowed disabled:opacity-45';

// 向量选择默认按索引匹配，重排默认跟随知识库设置。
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
  // 模型引用始终保存内部 ID，菜单只展示模型名称。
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
          className="inline-flex size-8 shrink-0 cursor-pointer items-center justify-center rounded-lg text-xs font-medium text-slate-600 transition-colors outline-none hover:bg-[#EFF6FF] hover:text-[#1D4ED8] focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30 sm:w-auto sm:gap-1.5 sm:px-2.5 sm:text-slate-700"
        >
          <SlidersHorizontal className="size-4 sm:size-3.5" />
          <span className="hidden sm:inline">模型配置</span>
          <ChevronDown className="hidden h-3 w-3 text-slate-400 sm:inline" />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          aria-label="按职责配置模型"
          side="top"
          align="end"
          sideOffset={8}
          className="z-50 flex w-max max-w-[calc(100vw-1rem)] flex-col overflow-hidden rounded-xl border border-slate-200 bg-white p-1.5 text-xs shadow-lg outline-none [max-height:min(28rem,var(--radix-popover-content-available-height))]"
        >
          {inProgress && <p className="shrink-0 px-2.5 pt-1.5 pb-1 text-slate-500">变更将在下一条消息生效</p>}
          {catalog.isPending && <p role="status" className="p-2.5 text-slate-500">正在加载模型…</p>}
          {!catalog.isPending && !roles.length && (
            <div className="flex items-center gap-3 p-2.5">
              <span role="status" className="max-w-64 text-slate-600">
                {catalog.error instanceof ModelCatalogContractError
                  ? catalog.error.message
                  : catalog.isError ? '模型列表加载失败' : '暂无模型'}
              </span>
              {catalog.isError ? (
                <button type="button" className="cursor-pointer font-medium text-[#1D4ED8]" onClick={() => void catalog.refetch()}>重试</button>
              ) : (
                <Link to="/settings?tab=models" state={{ returnTo: location.pathname }} className="font-medium text-[#1D4ED8]">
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
                    <section key={id} aria-label={label} className="border-t border-slate-100 pt-1 first:border-t-0 first:pt-0">
                      <h3 className="px-2.5 py-1.5 font-medium text-slate-500">{label}</h3>
                      {options.map((role) => {
                        const isActiveRole = activeRole === role.role;
                        return (
                          <button
                            key={role.role}
                            type="button"
                            aria-pressed={isActiveRole}
                            className={cn(rowClass, isActiveRole && 'bg-[#EFF6FF] font-semibold text-[#1D4ED8]')}
                            onClick={() => selectRole(role.role)}
                          >
                            <span
                              className={cn(
                                'shrink-0 font-medium transition-colors',
                                isActiveRole ? 'text-[#1D4ED8]' : 'text-slate-900 group-hover:text-[#1D4ED8]',
                              )}
                            >
                              {role.label}
                            </span>
                            <span
                              className={cn(
                                'ml-auto truncate transition-colors',
                                isActiveRole ? 'text-[#1D4ED8]/80' : 'text-slate-500 group-hover:text-[#1D4ED8]/80',
                              )}
                            >
                              {models[role.role] ? labelFor(models[role.role]!) : defaultLabel(role, labelFor)}
                            </span>
                            <ChevronRight
                              className={cn(
                                'h-3 w-3 shrink-0 transition-colors',
                                isActiveRole ? 'text-[#1D4ED8]' : 'text-slate-400 group-hover:text-[#1D4ED8]',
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
                <div className="flex min-h-0 w-64 max-w-full shrink-0 flex-col sm:ml-1.5 sm:border-l sm:border-slate-100 sm:pl-1.5">
                  <div className="shrink-0">
                    <h3 className="hidden px-2.5 py-1.5 font-medium text-slate-500 sm:block">{active.label}</h3>
                    <button type="button" className={cn(rowClass, 'sm:hidden')} onClick={() => selectRole(undefined)}>
                      <ArrowLeft className="h-3.5 w-3.5" />
                      {active.label}
                    </button>
                    {active.models.length > 8 && (
                      <div className="relative mb-1 px-1">
                        <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" />
                        <input
                          type="search"
                          value={query}
                          onChange={(e) => setQuery(e.target.value)}
                          placeholder="搜索模型…"
                          aria-label="搜索候选模型"
                          className="w-full rounded-lg border border-slate-200 bg-slate-50 py-1.5 pr-2 pl-7 text-xs text-slate-900 outline-none placeholder:text-slate-400 focus:border-[#1D4ED8] focus:bg-white focus:ring-2 focus:ring-[#1D4ED8]/15"
                        />
                      </div>
                    )}
                  </div>
                  <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
                    {filteredModels.length === 0 ? (
                      <p className="px-2.5 py-4 text-center text-slate-400">无匹配模型</p>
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
                            className={cn(rowClass, isSelected && 'bg-[#EFF6FF]/75 font-semibold text-[#1D4ED8]')}
                            onClick={() => { if (!isSelected) onChange(active.role, model); }}
                          >
                            <span className="min-w-0 flex-1 truncate" title={labelFor(model)}>{labelFor(model)}</span>
                            {isSelected && <Check className="h-3.5 w-3.5 shrink-0 text-[#1D4ED8]" />}
                          </button>
                        );
                      })
                    )}
                  </div>
                  {active.kind === 'embedding' && (
                    <p className="shrink-0 border-t border-slate-100 px-2.5 pt-1.5 pb-1 leading-relaxed text-slate-500">
                      {embeddingConflict && '已选模型与挂载索引不兼容，此会话按索引匹配'}
                      {!embeddingConflict && (attachedEmbeddingModels.length
                        ? '只能选与全部挂载索引兼容的模型'
                        : '指定模型后，仅检索使用该模型的知识库')}
                    </p>
                  )}
                  {active.kind === 'rerank' && (
                    <p className="shrink-0 border-t border-slate-100 px-2.5 pt-1.5 pb-1 text-slate-500">知识库启用重排时使用</p>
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
