// 个人音色列表子组件：收敛个人音色选择、试听、模型包导出与删除二次确认交互。

import { Download, Square, Trash2, Volume2 } from 'lucide-react';
import type { VoiceConfiguration } from '@/protocol/voice';
import { Button } from '@/shared/components/ui/Button';
import { isVoiceAvailable } from './preferences';

const badgeClass = 'shrink-0 rounded bg-slate-100 px-1.5 py-0.5 text-[11px] font-medium leading-none text-slate-600';

export interface VoiceProfileListProps {
  config: VoiceConfiguration;
  selectedVoiceId?: string;
  playingKey?: string;
  previewDisabled: boolean;
  deleteId?: string;
  isDeleting: boolean;
  remoteDeleteFailed: boolean;
  deletingVoiceId?: string;
  onSelect: (voiceId: string) => void;
  onTogglePreview: (voiceId: string) => void;
  onDownload: (voiceId: string, name: string) => void;
  onRequestDelete: (voiceId: string) => void;
  onCancelDelete: () => void;
  onConfirmDelete: (voiceId: string, options?: { localOnly?: boolean }) => void;
}

export function VoiceProfileList({
  config,
  selectedVoiceId,
  playingKey,
  previewDisabled,
  deleteId,
  isDeleting,
  remoteDeleteFailed,
  deletingVoiceId,
  onSelect,
  onTogglePreview,
  onDownload,
  onRequestDelete,
  onCancelDelete,
  onConfirmDelete,
}: VoiceProfileListProps) {
  if (!config.voices.length) {
    if (config.system_voices.length) return null;
    return (
      <p className="rounded-lg border border-dashed border-slate-200 bg-slate-50/70 px-3.5 py-3 text-center text-xs text-slate-500">
        尚未创建个人音色，可在下方导入模型或录制样本创建
      </p>
    );
  }

  return (
    <fieldset className="min-w-0 space-y-2">
      <legend className="sr-only">选择播报音色</legend>
      {config.voices.map((voice) => {
        const available = isVoiceAvailable(voice, config);
        const selected = selectedVoiceId === voice.id;
        const deleting = deleteId === voice.id;
        const previewing = playingKey === voice.id;
        const remoteFailure = !voice.is_local && deleting && remoteDeleteFailed && deletingVoiceId === voice.id;
        const modelLabel = voice.is_local
          ? undefined
          : config.tts_models.find((model) => model.id === voice.model_id)?.label;

        return (
          <div
            key={voice.id}
            className={`flex min-w-0 flex-wrap items-center gap-1.5 rounded-lg border px-3 py-2 transition-colors ${
              selected ? 'border-blue-200 bg-blue-50/40' : 'border-slate-200/80 bg-white'
            }`}
          >
            <label className="flex min-w-24 flex-1 cursor-pointer items-center gap-2.5">
              <input
                type="radio"
                name="voice-profile"
                className="shrink-0 accent-blue-600"
                checked={selected}
                disabled={!available}
                onChange={() => onSelect(voice.id)}
              />
              <span className="min-w-0">
                <span className="flex items-center gap-1.5">
                  <span className="truncate text-sm font-medium text-slate-900" title={voice.name}>{voice.name}</span>
                  {voice.is_local && <span className={badgeClass}>免费</span>}
                </span>
                {modelLabel && <span className="block truncate text-xs text-slate-500" title={modelLabel}>{modelLabel}</span>}
              </span>
            </label>
            {!available && (
              <span className="shrink-0 rounded-full bg-slate-100 px-2 py-0.5 text-xs text-slate-600">
                {voice.status === 'pending' ? '处理中' : voice.status === 'failed' ? '创建失败' : '模型不可用'}
              </span>
            )}
            {available && (
              <Button
                variant="ghost"
                size="icon"
                aria-label={(previewing ? '停止试听 ' : '试听 ') + voice.name}
                disabled={previewDisabled}
                onClick={() => onTogglePreview(voice.id)}
              >
                {previewing ? <Square className="size-3.5" /> : <Volume2 className="size-4" />}
              </Button>
            )}
            {voice.is_local && (
              <Button
                variant="ghost"
                size="icon"
                aria-label={'下载模型包 ' + voice.name}
                onClick={() => onDownload(voice.id, voice.name)}
              >
                <Download className="size-4" />
              </Button>
            )}
            {deleting ? (
              <div className="flex shrink-0 items-center gap-1">
                <Button
                  variant="danger"
                  size="sm"
                  disabled={isDeleting}
                  onClick={() => onConfirmDelete(voice.id)}
                >
                  {remoteFailure ? '重试删除' : '确认删除'}
                </Button>
                <Button variant="ghost" size="sm" disabled={isDeleting} onClick={onCancelDelete}>
                  取消
                </Button>
              </div>
            ) : (
              <Button
                variant="ghost"
                size="icon"
                className="hover:text-red-700"
                aria-label={'删除 ' + voice.name}
                disabled={isDeleting}
                onClick={() => onRequestDelete(voice.id)}
              >
                <Trash2 className="size-4" />
              </Button>
            )}
            {remoteFailure && (
              <div className="mt-1 flex basis-full flex-wrap items-center justify-between gap-2 rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-950">
                <p role="alert">百炼未确认删除，仅移除本地记录后音色可能仍保留在百炼</p>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={isDeleting}
                  onClick={() => onConfirmDelete(voice.id, { localOnly: true })}
                >
                  确认仅移除本地记录
                </Button>
              </div>
            )}
          </div>
        );
      })}
    </fieldset>
  );
}
