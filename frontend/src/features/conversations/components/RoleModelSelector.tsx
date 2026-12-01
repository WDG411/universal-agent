// 按职责展示后端候选模型。用户选择由工作区带入下一次执行请求。

import { useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { ArrowLeft, Check, ChevronDown, ChevronRight, SlidersHorizontal } from 'lucide-react';
import { ModelCatalogContractError, useModelCatalog } from '@/features/models/api';
import type { ModelRole, ModelRoleOptions, ModelSelections } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';

interface RoleModelSelectorProps {
  models: ModelSelections;
  attachedEmbeddingModels: string[];
  embeddingConflict: boolean;
  inProgress: boolean;
  onChange: (role: ModelRole, model?: string) => void;
}

const rowClass = 'flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left outline-none hover:bg-zinc-100 focus-visible:ring-2 focus-visible:ring-blue-500 disabled:opacity-45';

// 向量选择默认按索引匹配，重排默认跟随知识库设置。
function defaultLabel(option: ModelRoleOptions) {
  if (option.kind === 'embedding') return '按索引匹配';
  if (option.kind === 'rerank') return '跟随知识库';
  return option.default_model || '服务端默认';
}

export function RoleModelSelector({
  models, attachedEmbeddingModels, embeddingConflict, inProgress, onChange,
}: RoleModelSelectorProps) {
  const catalog = useModelCatalog();
  const [activeRole, setActiveRole] = useState<ModelRole>();
  const roles = catalog.data?.role_options ?? [];
  const active = roles.find((role) => role.role === activeRole);
  const selected = active && models[active.role];

  return (
    <Popover.Root onOpenChange={(open) => { if (!open) setActiveRole(undefined); }}>
      <Popover.Trigger asChild>
        <button
          type="button"
          className="flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-zinc-700 outline-none hover:bg-zinc-100 focus-visible:ring-2 focus-visible:ring-blue-500"
        >
          <SlidersHorizontal className="h-3.5 w-3.5" />
          模型配置
          <ChevronDown className="h-3 w-3 text-zinc-500" />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          aria-label="按职责配置模型"
          side="top"
          align="end"
          sideOffset={8}
          className="z-50 w-max max-w-[calc(100vw-1rem)] overflow-auto rounded-xl border border-zinc-200 bg-white p-1.5 text-xs shadow-lg outline-none [max-height:var(--radix-popover-content-available-height)]"
        >
          {inProgress && <p className="px-2.5 pt-1.5 pb-1 text-zinc-500">变更将在下一条消息生效</p>}
          {catalog.isPending && <p role="status" className="p-2.5 text-zinc-500">正在加载模型…</p>}
          {!catalog.isPending && !roles.length && (
            <div className="flex items-center gap-3 p-2.5">
              <span role="status" className="max-w-64 text-zinc-600">
                {catalog.error instanceof ModelCatalogContractError
                  ? catalog.error.message
                  : catalog.isError ? '模型列表加载失败' : '暂无可配置职责'}
              </span>
              <button type="button" className="font-medium text-blue-700" onClick={() => void catalog.refetch()}>
                重试
              </button>
            </div>
          )}
          {roles.length > 0 && (
            <div className="flex">
              <div className={cn('w-64 max-w-full shrink-0', active && 'hidden sm:block')}>
                <p className="px-2.5 py-1.5 font-medium text-zinc-500">职责</p>
                {roles.map((role) => (
                  <button
                    key={role.role}
                    type="button"
                    aria-pressed={activeRole === role.role}
                    className={cn(rowClass, activeRole === role.role && 'bg-zinc-100')}
                    onClick={() => setActiveRole(role.role)}
                  >
                    <span className="shrink-0 font-medium text-zinc-900">{role.label}</span>
                    <span className="ml-auto truncate text-zinc-500">{models[role.role] ?? defaultLabel(role)}</span>
                    <ChevronRight className="h-3 w-3 shrink-0 text-zinc-400" />
                  </button>
                ))}
              </div>
              {active && (
                <div className="w-64 max-w-full shrink-0 sm:ml-1.5 sm:border-l sm:border-zinc-100 sm:pl-1.5">
                  <h3 className="hidden px-2.5 py-1.5 font-medium text-zinc-500 sm:block">{active.label}</h3>
                  <button type="button" className={cn(rowClass, 'sm:hidden')} onClick={() => setActiveRole(undefined)}>
                    <ArrowLeft className="h-3.5 w-3.5" />
                    {active.label}
                  </button>
                  <button
                    type="button"
                    aria-pressed={!selected}
                    className={rowClass}
                    onClick={() => onChange(active.role)}
                  >
                    <span className="flex-1">
                      使用默认 <span className="text-zinc-500">· {defaultLabel(active)}</span>
                    </span>
                    {!selected && <Check className="h-3.5 w-3.5 shrink-0 text-blue-700" />}
                  </button>
                  {active.models.map((model) => {
                    // 挂载范围存在不同向量模型时，禁用无法覆盖整组索引的候选项。
                    const incompatible = active.kind === 'embedding' &&
                      attachedEmbeddingModels.some((attached) => attached !== model);
                    return (
                      <button
                        key={model}
                        type="button"
                        aria-pressed={selected === model}
                        disabled={incompatible}
                        className={rowClass}
                        onClick={() => onChange(active.role, model)}
                      >
                        <span className="min-w-0 flex-1 truncate" title={model}>{model}</span>
                        {selected === model && <Check className="h-3.5 w-3.5 shrink-0 text-blue-700" />}
                      </button>
                    );
                  })}
                  {active.kind === 'embedding' && (
                    <p className="px-2.5 pt-1.5 pb-2 leading-relaxed text-zinc-500">
                      {embeddingConflict && '已选模型与挂载索引不兼容，此会话按索引匹配。'}
                      {!embeddingConflict && (attachedEmbeddingModels.length
                        ? '只能选与全部挂载索引兼容的模型。'
                        : '指定模型后，仅检索使用该模型的知识库。')}
                    </p>
                  )}
                  {active.kind === 'rerank' && (
                    <p className="px-2.5 pt-1.5 pb-2 text-zinc-500">知识库启用重排时使用。</p>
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
