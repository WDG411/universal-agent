// 按职责展示后端候选模型。用户选择由工作区带入下一次执行请求。

import { Link, useLocation } from 'react-router-dom';
import { useState } from 'react';  // 使用 React 的状态和生命周期能力。
import * as Popover from '@radix-ui/react-popover';  // 借用无障碍控件基元及其交互语义。
import { ArrowLeft, Check, ChevronDown, ChevronRight, Search, SlidersHorizontal } from 'lucide-react';  // 使用轻量图标表达操作。
import { ModelCatalogContractError, useModelCatalog } from '@/features/models/api';  // 引入 @/features/models/api 提供的能力。
import { modelRoleGroups } from '@/features/models/labels';  // 引入 @/features/models/labels 提供的能力。
import type { ModelRole, ModelRoleOptions, ModelSelections } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

interface RoleModelSelectorProps {  // 定义 RoleModelSelectorProps 所使用的字段或可选类型。
  models: ModelSelections;  // 提供 models 的值或类型约束。
  attachedEmbeddingModels: string[];  // 提供 attachedEmbeddingModels 的值或类型约束。
  embeddingConflict: boolean;  // 提供 embeddingConflict 的值或类型约束。
  inProgress: boolean;  // 提供 inProgress 的值或类型约束。
  disabled: boolean;
  onChange: (role: ModelRole, model: string) => void;  // 记录输入值变化时更新上层状态。
}  // 结束或衔接当前声明、表达式或组件参数。

const rowClass = 'flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left outline-none hover:bg-zinc-100 focus-visible:ring-2 focus-visible:ring-blue-500 disabled:opacity-45';  // 计算或保存 rowClass。

// 向量选择默认按索引匹配，重排默认跟随知识库设置。
function defaultLabel(option: ModelRoleOptions, labelFor: (id: string) => string) {  // 声明 defaultLabel 的调用入口及其输入约定。
  if (option.kind === 'embedding') return '按索引匹配';  // 仅在当前条件满足时执行后续逻辑。
  if (option.kind === 'rerank') return '跟随知识库';  // 仅在当前条件满足时执行后续逻辑。
  return option.default_model ? labelFor(option.default_model) : '选择模型';  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export function RoleModelSelector({  // 将服务端按职责提供的候选模型渲染成单轮覆盖选择器。
  models, attachedEmbeddingModels, embeddingConflict, inProgress, onChange,  // 补全当前数据结构或表达式的这一项。
  disabled,
}: RoleModelSelectorProps) {  // 补全当前数据结构或表达式的这一项。
  const catalog = useModelCatalog();  // 从 Hook 取得并跟踪 catalog。
  const [activeRole, setActiveRole] = useState<ModelRole>();  // 从 Hook 取得并跟踪当前正在配置的模型职责。
  const [query, setQuery] = useState('');
  const location = useLocation();
  const roles = catalog.data?.role_options.filter((role) => role.models.length > 0) ?? [];
  // 模型引用始终保存内部 ID，菜单只展示模型名称。
  const labelFor = (id: string) => catalog.data?.model_labels?.[id] ?? '未命名模型';  // 计算或保存 labelFor。
  const active = roles.find((role) => role.role === activeRole);  // 计算或保存 active。
  const selected = active && models[active.role];  // 计算或保存 selected。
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

  return (  // 返回当前状态下的组件内容。
    <Popover.Root onOpenChange={(open) => { if (!open) selectRole(undefined); }}>{/* 渲染 Popover.Root 组件或元素。 */}
      <Popover.Trigger asChild>{/* 渲染 Popover.Trigger 组件或元素。 */}
        <button /* 显示可操作按钮。 */
          type="button" /* 设置声明控件语义或载荷类型。 */
          className="flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-zinc-700 outline-none hover:bg-zinc-100 focus-visible:ring-2 focus-visible:ring-blue-500" /* 记录保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <SlidersHorizontal className="h-3.5 w-3.5" />{/* 渲染 SlidersHorizontal 组件或元素。 */}
          模型配置{/* 呈现当前控件的可见文本或子项。 */}
          <ChevronDown className="h-3 w-3 text-zinc-500" />{/* 渲染 ChevronDown 组件或元素。 */}
        </button>{/* 结束 button 对应的界面区域。 */}
      </Popover.Trigger>{/* 结束 Popover.Trigger 对应的界面区域。 */}
      <Popover.Portal>{/* 渲染 Popover.Portal 组件或元素。 */}
        <Popover.Content /* 渲染 Popover.Content 组件或元素。 */
          aria-label="按职责配置模型" /* 设置向辅助技术提供控件的可读名称。 */
          side="top" /* 提供 side 的值或类型约束。 */
          align="end" /* 提供 align 的值或类型约束。 */
          sideOffset={8} /* 提供 sideOffset 的值或类型约束。 */
          className="z-50 flex w-max max-w-[calc(100vw-1rem)] flex-col overflow-hidden rounded-xl border border-zinc-200 bg-white p-1.5 text-xs shadow-lg outline-none [max-height:min(28rem,var(--radix-popover-content-available-height))]" /* 左右两栏独立滚动，外层固定可视高度。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          {inProgress && <p className="shrink-0 px-2.5 pt-1.5 pb-1 text-zinc-500">变更将在下一条消息生效</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
          {catalog.isPending && <p role="status" className="p-2.5 text-zinc-500">正在加载模型…</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
          {!catalog.isPending && !roles.length && (  // 补全当前数据结构或表达式的这一项。
            <div className="flex items-center gap-3 p-2.5">{/* 用容器组织本组内容和布局。 */}
              <span role="status" className="max-w-64 text-zinc-600">{/* 渲染行内文字或图标。 */}
                {catalog.error instanceof ModelCatalogContractError  // 补全当前数据结构或表达式的这一项。
                  ? catalog.error.message  // 补全当前数据结构或表达式的这一项。
                  : catalog.isError ? '模型列表加载失败' : '暂无模型'}
              </span>
              {catalog.isError ? (
                <button type="button" className="font-medium text-blue-700" onClick={() => void catalog.refetch()}>重试</button>
              ) : (
                <Link to="/settings?tab=models" state={{ returnTo: location.pathname }} className="font-medium text-blue-700">
                  模型控制台
                </Link>
              )}
            </div>  // 结束 div 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          {roles.length > 0 && (  // 补全当前数据结构或表达式的这一项。
            <div className="flex min-h-0 flex-1">{/* 用容器组织本组内容和布局。 */}
              <div className={cn('w-64 max-w-full shrink-0 overflow-y-auto overscroll-contain', active && 'hidden sm:block sm:pr-1')}>{/* 左栏职责列表独立滚动。 */}
                {modelRoleGroups.map(({ id, label }) => {  // 补全当前数据结构或表达式的这一项。
                  // 只展示目录中属于这个分组的职责，仍以各职责返回的候选项为准。
                  const options = roles.filter((role) => role.group === id);  // 计算或保存供用户选择的选项。
                  if (!options.length) return null;  // 仅在当前条件满足时执行后续逻辑。
                  return (  // 返回当前状态下的组件内容。
                    <section key={id} aria-label={label} className="border-t border-zinc-100 pt-1 first:border-t-0 first:pt-0">{/* 组织同一主题的界面区域。 */}
                      <h3 className="px-2.5 py-1.5 font-medium text-zinc-500">{label}</h3>{/* 渲染 h3 组件或元素。 */}
                      {options.map((role) => (  // 补全当前数据结构或表达式的这一项。
                        <button /* 显示可操作按钮。 */
                          key={role.role} /* 设置保持列表项在刷新和排序后的身份。 */
                          type="button" /* 设置声明控件语义或载荷类型。 */
                          aria-pressed={activeRole === role.role} /* 设置向辅助技术公布当前按下状态。 */
                          className={cn(rowClass, activeRole === role.role && 'bg-zinc-100')} /* 设置保持组件基础样式并合并局部样式。 */
                          onClick={() => selectRole(role.role)} /* 设置在用户点击时触发动作。 */
                        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                          <span className="shrink-0 font-medium text-zinc-900">{role.label}</span>{/* 渲染行内文字或图标。 */}
                          <span className="ml-auto truncate text-zinc-500">{models[role.role] ? labelFor(models[role.role]!) : defaultLabel(role, labelFor)}</span>{/* 渲染行内文字或图标。 */}
                          <ChevronRight className="h-3 w-3 shrink-0 text-zinc-400" />{/* 渲染 ChevronRight 组件或元素。 */}
                        </button>  // 结束 button 对应的界面区域。
                      ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    </section>  // 结束 section 对应的界面区域。
                  );  // 结束或衔接当前声明、表达式或组件参数。
                })}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
              {active && (  // 补全当前数据结构或表达式的这一项。
                <div className="flex min-h-0 w-64 max-w-full shrink-0 flex-col sm:ml-1.5 sm:border-l sm:border-zinc-100 sm:pl-1.5">{/* 右栏候选模型独立滚动，标题与搜索框固定顶部。 */}
                  <div className="shrink-0">
                    <h3 className="hidden px-2.5 py-1.5 font-medium text-zinc-500 sm:block">{active.label}</h3>{/* 渲染 h3 组件或元素。 */}
                    <button type="button" className={cn(rowClass, 'sm:hidden')} onClick={() => selectRole(undefined)}>{/* 显示可操作按钮。 */}
                      <ArrowLeft className="h-3.5 w-3.5" />{/* 渲染 ArrowLeft 组件或元素。 */}
                      {active.label}{/* 将表达式计算的值放入当前界面区域。 */}
                    </button>{/* 结束 button 对应的界面区域。 */}
                    {active.models.length > 8 && (
                      <div className="relative mb-1 px-1">
                        <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-zinc-400" />
                        <input
                          type="search"
                          value={query}
                          onChange={(e) => setQuery(e.target.value)}
                          placeholder="搜索模型…"
                          aria-label="搜索候选模型"
                          className="w-full rounded-lg border border-zinc-200 bg-zinc-50 py-1.5 pr-2 pl-7 text-xs text-zinc-900 outline-none placeholder:text-zinc-400 focus:border-blue-500 focus:bg-white"
                        />
                      </div>
                    )}
                  </div>
                  <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
                    {filteredModels.length === 0 ? (
                      <p className="px-2.5 py-4 text-center text-zinc-400">无匹配模型</p>
                    ) : (
                      filteredModels.map((model) => {  // 补全当前数据结构或表达式的这一项。
                        // 挂载范围存在不同向量模型时，禁用无法覆盖整组索引的候选项。
                        const incompatible = active.kind === 'embedding' &&  // 计算或保存 incompatible。
                          attachedEmbeddingModels.some((attached) => attached !== model);  // 执行 attachedEmbeddingModels.some，更新或消费当前数据。
                        return (  // 返回当前状态下的组件内容。
                          <button /* 显示可操作按钮。 */
                            key={model} /* 设置保持列表项在刷新和排序后的身份。 */
                            type="button" /* 设置声明控件语义或载荷类型。 */
                            aria-pressed={selected === model} /* 设置向辅助技术公布当前按下状态。 */
                            disabled={disabled || incompatible}
                            className={rowClass} /* 设置保持组件基础样式并合并局部样式。 */
                            onClick={() => { if (selected !== model) onChange(active.role, model); }} /* 设置在用户点击时触发动作。 */
                          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                            <span className="min-w-0 flex-1 truncate" title={labelFor(model)}>{labelFor(model)}</span>{/* 渲染行内文字或图标。 */}
                            {selected === model && <Check className="h-3.5 w-3.5 shrink-0 text-blue-700" />}{/* 仅在相应状态成立时显示这部分内容。 */}
                          </button>  // 结束 button 对应的界面区域。
                        );  // 结束或衔接当前声明、表达式或组件参数。
                      })
                    )}
                  </div>
                  {active.kind === 'embedding' && (  // 补全当前数据结构或表达式的这一项。
                    <p className="shrink-0 border-t border-zinc-100 px-2.5 pt-1.5 pb-1 leading-relaxed text-zinc-500">{/* 呈现说明或提示文本。 */}
                      {embeddingConflict && '已选模型与挂载索引不兼容，此会话按索引匹配。'}{/* 仅在相应状态成立时显示这部分内容。 */}
                      {!embeddingConflict && (attachedEmbeddingModels.length  // 补全当前数据结构或表达式的这一项。
                        ? '只能选与全部挂载索引兼容的模型。'  // 补全当前数据结构或表达式的这一项。
                        : '指定模型后，仅检索使用该模型的知识库。')}{/* 呈现当前控件的可见文本或子项。 */}
                    </p>  // 结束 p 对应的界面区域。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  {active.kind === 'rerank' && (  // 补全当前数据结构或表达式的这一项。
                    <p className="shrink-0 border-t border-zinc-100 px-2.5 pt-1.5 pb-1 text-zinc-500">知识库启用重排时使用。</p>  // 呈现说明或提示文本。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                </div>  // 结束 div 对应的界面区域。
              )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
            </div>  // 结束 div 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </Popover.Content>{/* 结束 Popover.Content 对应的界面区域。 */}
      </Popover.Portal>{/* 结束 Popover.Portal 对应的界面区域。 */}
    </Popover.Root>  // 结束 Popover.Root 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
