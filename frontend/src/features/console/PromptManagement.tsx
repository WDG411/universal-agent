// 控制台系统提示词管理：支持在线编辑、保存与一键重置各模型职责的默认系统提示词及合规条款。

import { FileText, Loader2, RotateCcw, Save } from 'lucide-react';
import { useMemo, useState } from 'react';
import { toast } from 'sonner';
import type { SystemPromptItem, SystemPromptRole } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import { useConsolePrompts, useResetConsolePrompt, useUpdateConsolePrompt } from './api';

const ROLE_LABELS: Record<SystemPromptRole, string> = {
  router: '意图路由',
  chitchat: '闲聊模型',
  normal: '通用模型',
  voice: '实时语音',
  auto_title: '自动标题',
  reviewer: '合规审核',
  document_repair: '解析修复',
  pstn_outbound: '代打电话',
  pstn_protocol: '通话协议',
  pstn_opening_generator: '开场白生成',
};

export function PromptManagement() {
  const promptsQuery = useConsolePrompts();
  const updateMutation = useUpdateConsolePrompt();
  const resetMutation = useResetConsolePrompt();

  const items = useMemo(() => promptsQuery.data ?? [], [promptsQuery.data]);
  const [selectedKey, setSelectedKey] = useState<string>('router');
  const [drafts, setDrafts] = useState<Record<string, string>>({});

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
      toast.error(getErrorMessage(error, '保存提示词失败'));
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
      toast.success(`已重置${updated.name}为默认`);
    } catch (error) {
      toast.error(getErrorMessage(error, '重置默认提示词失败'));
    }
  }

  if (promptsQuery.isPending) {
    return (
      <div className="flex items-center justify-center py-16 text-sm text-on-surface-variant">
        <Loader2 aria-hidden="true" className="mr-2 size-4 animate-spin text-primary" />
        正在加载系统提示词
      </div>
    );
  }

  if (promptsQuery.isError) {
    return (
      <div className="rounded-2xl border border-error/25 bg-error-container p-5 text-sm text-on-error-container">
        加载系统提示词失败，请刷新重试
      </div>
    );
  }

  return (
    <div className="grid grid-cols-1 gap-4 lg:grid-cols-[260px_minmax(0,1fr)]">
      <div className="flex flex-row gap-2 overflow-x-auto pb-1 lg:flex-col lg:overflow-visible lg:pb-0">
        {items.map((item) => {
          const isActive = item.key === activeItem?.key;
          const itemDirty = (drafts[item.key] ?? item.content).trim() !== item.content.trim();
          return (
            <button
              key={item.key}
              type="button"
              onClick={() => setSelectedKey(item.key)}
              className={cn(
                'flex min-w-[180px] shrink-0 cursor-pointer flex-col gap-1.5 rounded-2xl border p-3.5 text-left transition-colors lg:min-w-0',
                isActive
                  ? 'border-primary/50 bg-primary/8 shadow-subtle'
                  : 'border-outline-variant bg-surface-container-lowest hover:border-outline hover:bg-surface-container-low dark:bg-surface-container-low',
              )}
            >
              <span className="truncate text-[13px] font-semibold text-on-surface">{item.name}</span>
              <div className="flex items-center justify-between gap-2 text-[11px] text-on-surface-variant">
                <span className="font-mono">{ROLE_LABELS[item.role]}</span>
                {itemDirty ? <span className="font-medium text-warning">未保存</span> : null}
              </div>
            </button>
          );
        })}
      </div>

      {activeItem ? (
        <section className="flex flex-col gap-4 rounded-2xl border border-outline-variant bg-surface-container-lowest p-5 shadow-subtle dark:bg-surface-container-low">
          <div className="flex flex-wrap items-start justify-between gap-3 border-b border-outline-variant/70 pb-4">
            <div className="flex min-w-0 items-start gap-3">
              <span className="flex size-9 shrink-0 items-center justify-center rounded-xl bg-primary/14 text-primary">
                <FileText aria-hidden="true" className="size-4" />
              </span>
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="font-headline text-[15px] font-semibold text-on-surface">{activeItem.name}</h2>
                  <span className="rounded-md bg-surface-container px-2 py-0.5 font-mono text-[11px] font-medium text-on-surface-variant">
                    {activeItem.key}
                  </span>
                </div>
                <p className="mt-1 text-xs text-on-surface-variant">{activeItem.description}</p>
              </div>
            </div>

            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="outline"
                disabled={!activeItem.is_customized || busy}
                onClick={() => { void handleReset(); }}
              >
                <RotateCcw aria-hidden="true" className="size-3.5" />
                重置默认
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

          <textarea
            aria-label={activeItem.name}
            value={currentDraft}
            onChange={(event) => {
              const nextValue = event.target.value;
              setDrafts((prev) => ({ ...prev, [activeItem.key]: nextValue }));
            }}
            placeholder={activeItem.allow_empty ? '留空表示不注入该层提示词（管理员可随时恢复默认）' : '请输入系统提示词内容'}
            rows={14}
            className="min-h-[300px] w-full resize-y rounded-xl border border-outline-variant bg-surface-container-low p-3.5 font-mono text-[13px] leading-relaxed text-on-surface placeholder:text-on-surface-variant/65 transition-colors focus:border-primary focus:bg-surface-container-lowest focus:outline-none focus:ring-2 focus:ring-primary/20 dark:bg-surface-container dark:focus:bg-surface-container-high"
          />
        </section>
      ) : null}
    </div>
  );
}
