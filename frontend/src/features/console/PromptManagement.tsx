// 控制台系统提示词管理：支持在线查看、编辑与一键恢复各模型职责的默认系统提示词及合规条款。

import { Eye, EyeOff, FileText, Loader2, RotateCcw, Save } from 'lucide-react';
import { useMemo, useState } from 'react';
import { toast } from 'sonner';
import type { SystemPromptItem, SystemPromptRole } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { useConsolePrompts, useResetConsolePrompt, useUpdateConsolePrompt } from './api';

const ROLE_LABELS: Record<SystemPromptRole, string> = {
  router: '意图路由',
  chitchat: '闲聊模型',
  normal: '通用模型',
  reviewer: '合规审核',
};

function formatUpdatedAt(iso: string | null | undefined): string {
  if (!iso) return '内置默认';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat('zh-CN', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  }).format(date);
}

export function PromptManagement() {
  const promptsQuery = useConsolePrompts();
  const updateMutation = useUpdateConsolePrompt();
  const resetMutation = useResetConsolePrompt();

  const items = useMemo(() => promptsQuery.data ?? [], [promptsQuery.data]);
  const [selectedKey, setSelectedKey] = useState<string>('router');
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [showDefault, setShowDefault] = useState(false);

  const activeItem: SystemPromptItem | undefined = useMemo(
    () => items.find((item) => item.key === selectedKey) ?? items[0],
    [items, selectedKey],
  );

  const currentDraft = activeItem
    ? (drafts[activeItem.key] ?? activeItem.content)
    : '';
  const isDirty = activeItem ? currentDraft.trim() !== activeItem.content.trim() : false;
  const isEmptyInvalid = activeItem ? !activeItem.allow_empty && currentDraft.trim().length === 0 : false;
  const busy = updateMutation.isPending || resetMutation.isPending;

  async function handleSave() {
    if (!activeItem || isEmptyInvalid) return;
    try {
      const updated = await updateMutation.mutateAsync({
        key: activeItem.key,
        content: currentDraft,
      });
      setDrafts((prev) => {
        const next = { ...prev };
        delete next[updated.key];
        return next;
      });
      toast.success(`已保存${updated.name}`);
    } catch (error) {
      toast.error(error instanceof ApiError ? error.message : '保存提示词失败');
    }
  }

  async function handleReset() {
    if (!activeItem) return;
    try {
      const updated = await resetMutation.mutateAsync({ key: activeItem.key });
      setDrafts((prev) => {
        const next = { ...prev };
        delete next[updated.key];
        return next;
      });
      toast.success(`已恢复${updated.name}为默认`);
    } catch (error) {
      toast.error(error instanceof ApiError ? error.message : '恢复默认提示词失败');
    }
  }

  if (promptsQuery.isPending) {
    return (
      <div className="flex items-center justify-center py-16 text-sm text-[#64748B]">
        <Loader2 aria-hidden="true" className="mr-2 size-4 animate-spin text-[#1D4ED8]" />
        正在加载系统提示词
      </div>
    );
  }

  if (promptsQuery.isError) {
    return (
      <div className="rounded-xl border border-[#FECACA] bg-[#FEF2F2] p-5 text-sm text-[#991B1B]">
        加载系统提示词失败，请刷新重试
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center justify-between gap-3">
        <h1 className="font-headline text-lg font-semibold text-[#0F172A]">提示词管理</h1>
      </div>

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-[260px_minmax(0,1fr)]">
        <div className="flex flex-row gap-2 overflow-x-auto pb-1 lg:flex-col lg:overflow-visible lg:pb-0">
          {items.map((item) => {
            const isActive = item.key === activeItem?.key;
            const itemDirty = (drafts[item.key] ?? item.content).trim() !== item.content.trim();
            return (
              <button
                key={item.key}
                type="button"
                onClick={() => {
                  setSelectedKey(item.key);
                  setShowDefault(false);
                }}
                className={cn(
                  'flex min-w-[200px] shrink-0 cursor-pointer flex-col gap-1.5 rounded-xl border p-3.5 text-left transition-colors lg:min-w-0',
                  isActive
                    ? 'border-[#1D4ED8] bg-[#EFF6FF]/70 shadow-[0_1px_2px_rgba(29,78,216,0.08)]'
                    : 'border-[#E2E8F0] bg-white hover:border-[#CBD5E1] hover:bg-[#F8FAFC]',
                )}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-[13px] font-semibold text-[#0F172A]">{item.name}</span>
                  <span
                    className={cn(
                      'shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium',
                      item.is_customized
                        ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                        : 'bg-[#F1F5F9] text-[#475569]',
                    )}
                  >
                    {item.is_customized ? '已自定义' : '默认'}
                  </span>
                </div>
                <div className="flex items-center justify-between gap-2 text-[11px] text-[#64748B]">
                  <span className="font-mono">{ROLE_LABELS[item.role]}</span>
                  {itemDirty ? <span className="font-medium text-[#D97706]">未保存</span> : null}
                </div>
              </button>
            );
          })}
        </div>

        {activeItem ? (
          <section className="flex flex-col gap-4 rounded-xl border border-[#E2E8F0] bg-white p-5 shadow-[0_1px_2px_rgba(15,23,42,0.03)]">
            <div className="flex flex-wrap items-start justify-between gap-3 border-b border-[#F1F5F9] pb-4">
              <div className="flex min-w-0 items-start gap-3">
                <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-[#DBEAFE] text-[#1D4ED8]">
                  <FileText aria-hidden="true" className="size-4" />
                </span>
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="font-headline text-[15px] font-semibold text-[#0F172A]">{activeItem.name}</h2>
                    <span className="rounded bg-[#F1F5F9] px-2 py-0.5 font-mono text-[11px] font-medium text-[#475569]">
                      {activeItem.key}
                    </span>
                    <span
                      className={cn(
                        'rounded-full px-2 py-0.5 text-[11px] font-medium',
                        activeItem.is_customized
                          ? 'bg-[#DBEAFE] text-[#1D4ED8]'
                          : 'bg-[#F1F5F9] text-[#475569]',
                      )}
                    >
                      {activeItem.is_customized ? '已自定义' : '默认'}
                    </span>
                  </div>
                  <p className="mt-1 text-xs text-[#64748B]">{activeItem.description}</p>
                </div>
              </div>

              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => setShowDefault((prev) => !prev)}
                >
                  {showDefault ? <EyeOff aria-hidden="true" className="size-3.5" /> : <Eye aria-hidden="true" className="size-3.5" />}
                  {showDefault ? '隐藏默认' : '查看默认'}
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!activeItem.is_customized || busy}
                  onClick={() => { void handleReset(); }}
                >
                  <RotateCcw aria-hidden="true" className="size-3.5" />
                  恢复默认
                </Button>
                <Button
                  size="sm"
                  disabled={!isDirty || isEmptyInvalid || busy}
                  onClick={() => { void handleSave(); }}
                >
                  {updateMutation.isPending
                    ? <Loader2 aria-hidden="true" className="size-3.5 animate-spin" />
                    : <Save aria-hidden="true" className="size-3.5" />}
                  保存
                </Button>
              </div>
            </div>

            <div className="flex flex-col gap-2">
              <textarea
                aria-label={activeItem.name}
                value={currentDraft}
                onChange={(event) => {
                  const nextValue = event.target.value;
                  setDrafts((prev) => ({ ...prev, [activeItem.key]: nextValue }));
                }}
                placeholder={activeItem.allow_empty ? '在此输入规则说明或使用条款正文，留空表示不启用内联条款' : '请输入系统提示词内容'}
                rows={14}
                className="min-h-[300px] w-full resize-y rounded-lg border border-[#CBD5E1] bg-[#F8FAFC] p-3.5 font-mono text-[13px] leading-relaxed text-[#0F172A] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/15"
              />
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-[#64748B]">
                <span>{currentDraft.length} 字</span>
                <span>更新：{formatUpdatedAt(activeItem.updated_at)}</span>
              </div>
            </div>

            {showDefault ? (
              <div className="rounded-lg border border-[#E2E8F0] bg-[#F8FAFC] p-3.5">
                <div className="mb-2 flex items-center justify-between text-xs font-medium text-[#475569]">
                  <span>内置默认内容</span>
                  <span>{activeItem.default_content.length} 字</span>
                </div>
                <pre className="max-h-60 overflow-y-auto whitespace-pre-wrap break-words font-mono text-xs leading-relaxed text-[#334155]">
                  {activeItem.default_content || '（默认留空）'}
                </pre>
              </div>
            ) : null}
          </section>
        ) : null}
      </div>
    </div>
  );
}
