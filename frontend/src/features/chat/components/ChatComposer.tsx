import { useState, type KeyboardEvent } from 'react';
import { Link } from 'react-router-dom';
import { Cpu, PhoneCall, SendHorizontal, Settings2, Square } from 'lucide-react';
import type { ModelOption } from '@/protocol/conversations';
import { PillBadge } from '@/shared/components/PillBadge';
import { useChatStore } from '../chatStore';

interface ChatComposerProps {
  models: ModelOption[];
  isStreaming: boolean;
  onSend: (text: string) => void;
  onStop: () => void;
  onOpenVoiceCall: () => void;
}

export function ChatComposer({
  models,
  isStreaming,
  onSend,
  onStop,
  onOpenVoiceCall,
}: ChatComposerProps) {
  const [draft, setDraft] = useState('');
  const selectedModelId = useChatStore((state) => state.selectedModelId);
  const setSelectedModelId = useChatStore((state) => state.setSelectedModelId);

  const selectedModel = models.find((m) => m.id === selectedModelId) ?? models[0];
  const hasModels = models.length > 0;

  function submitDraft() {
    const trimmed = draft.trim();
    if (!trimmed || isStreaming || !hasModels) {
      return;
    }
    setDraft('');
    onSend(trimmed);
  }

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      submitDraft();
    }
  }

  return (
    <div className="border-t border-slate-200 bg-white px-4 py-3.5 sm:px-8">
      <div className="mx-auto max-w-3xl rounded-2xl border border-slate-200 bg-slate-50/70 p-2.5 focus-within:border-slate-400 focus-within:bg-white">
        <textarea
          rows={2}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={handleKeyDown}
          disabled={!hasModels}
          placeholder={
            hasModels
              ? '输入问题，按 Enter 发送，Shift + Enter 换行'
              : '请先在「模型与 API 配置」中添加你自己的平台与 API Key'
          }
          className="w-full resize-none bg-transparent px-2 py-1 text-sm text-slate-900 placeholder:text-slate-400 focus:outline-none disabled:cursor-not-allowed disabled:opacity-60"
        />

        <div className="mt-2 flex flex-wrap items-center justify-between gap-2 border-t border-slate-100 pt-2">
          <div className="flex flex-wrap items-center gap-2">
            <div className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-2.5 py-1">
              <Cpu className="h-3.5 w-3.5 shrink-0 text-slate-500" />
              <select
                aria-label="选择对话模型"
                value={selectedModel?.id ?? ''}
                disabled={!hasModels}
                onChange={(e) => setSelectedModelId(e.target.value)}
                className="max-w-[220px] truncate bg-transparent text-xs font-medium text-slate-700 focus:outline-none disabled:cursor-not-allowed disabled:text-slate-400"
              >
                {hasModels ? (
                  models.map((model) => (
                    <option key={model.id} value={model.id}>
                      {model.label || model.id}
                    </option>
                  ))
                ) : (
                  <option value="">暂无可用模型</option>
                )}
              </select>
            </div>

            {selectedModel?.provider ? <PillBadge>{selectedModel.provider}</PillBadge> : null}

            <Link
              to="/models"
              title="管理模型与 API 配置"
              className={
                hasModels
                  ? 'inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-2 py-1 text-xs font-medium text-slate-600 hover:bg-slate-100 hover:text-slate-900'
                  : 'inline-flex items-center gap-1.5 rounded-lg border border-amber-300 bg-amber-50 px-2.5 py-1 text-xs font-medium text-amber-800 hover:bg-amber-100'
              }
            >
              <Settings2 className="h-3.5 w-3.5" />
              {hasModels ? '管理模型' : '去配置模型'}
            </Link>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onOpenVoiceCall}
              className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100"
            >
              <PhoneCall className="h-3.5 w-3.5" />
              语音通话
            </button>

            {isStreaming ? (
              <button
                type="button"
                onClick={onStop}
                className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-rose-700"
              >
                <Square className="h-3.5 w-3.5" />
                停止生成
              </button>
            ) : (
              <button
                type="button"
                onClick={submitDraft}
                disabled={!draft.trim() || !hasModels}
                className="inline-flex items-center gap-1.5 rounded-lg bg-slate-900 px-3.5 py-1.5 text-xs font-medium text-white hover:bg-slate-800 disabled:cursor-not-allowed disabled:opacity-40"
              >
                <SendHorizontal className="h-3.5 w-3.5" />
                发送
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
