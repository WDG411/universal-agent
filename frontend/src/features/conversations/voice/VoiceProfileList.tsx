// 个人音色下拉选择子组件：以统一 Select 下拉框呈现多个已存个人音色，并收敛试听与删除确认交互。

import { useState } from 'react';
import { Square, Trash2, Volume2 } from 'lucide-react';
import type { VoiceConfiguration } from '@/protocol/voice';
import { Button } from '@/shared/components/ui/Button';
import { Select, type SelectOption } from '@/shared/components/ui/Select';
import { isVoiceAvailable } from './preferences';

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
  onRequestDelete,
  onCancelDelete,
  onConfirmDelete,
}: VoiceProfileListProps) {
  const [inspectedId, setInspectedId] = useState<string>();

  if (!config.voices.length) {
    if (config.system_voices.length) return null;
    return (
      <p className="rounded-xl border border-dashed border-outline-variant bg-surface-container-low px-3.5 py-3 text-center text-xs text-on-surface-variant">
        暂无个人音色，请先启用系统播报音色
      </p>
    );
  }

  const activePersonalVoice = config.voices.find((voice) => voice.id === selectedVoiceId);
  const currentVoice = activePersonalVoice ?? config.voices.find((voice) => voice.id === inspectedId);
  const available = currentVoice ? isVoiceAvailable(currentVoice, config) : false;
  const previewing = Boolean(currentVoice && playingKey === currentVoice.id);
  const deleting = Boolean(currentVoice && deleteId === currentVoice.id);
  const remoteFailure = Boolean(
    currentVoice && !currentVoice.is_local && deleting && remoteDeleteFailed && deletingVoiceId === currentVoice.id,
  );

  const options: SelectOption[] = config.voices.map((voice) => {
    const voiceAvailable = isVoiceAvailable(voice, config);
    const statusBadge = !voiceAvailable
      ? (voice.status === 'pending' ? '处理中' : voice.status === 'failed' ? '创建失败' : '模型不可用')
      : undefined;
    const modelLabel = voice.is_local
      ? undefined
      : config.tts_models.find((model) => model.id === voice.model_id)?.label;
    return {
      value: voice.id,
      label: voice.name,
      badge: statusBadge,
      description: modelLabel,
    };
  });

  function handleSelectVoice(nextId: string) {
    const target = config.voices.find((voice) => voice.id === nextId);
    if (!target) return;
    if (deleteId && deleteId !== nextId) {
      onCancelDelete();
    }
    if (isVoiceAvailable(target, config)) {
      setInspectedId(undefined);
      onSelect(nextId);
    } else {
      setInspectedId(nextId);
    }
  }

  return (
    <div className="min-w-0 space-y-2">
      <div className="flex items-center gap-1.5">
        <Select
          ariaLabel="个人音色"
          className="min-w-0 flex-1"
          value={currentVoice?.id ?? ''}
          placeholder="选择个人音色"
          options={options}
          onValueChange={handleSelectVoice}
        />
        {currentVoice && available && (
          <Button
            variant="ghost"
            size="icon"
            aria-label={(previewing ? '停止试听 ' : '试听 ') + currentVoice.name}
            disabled={previewDisabled}
            onClick={() => onTogglePreview(currentVoice.id)}
          >
            {previewing ? <Square className="size-3.5" /> : <Volume2 className="size-4" />}
          </Button>
        )}
        {currentVoice && !deleting && (
          <Button
            variant="ghost"
            size="icon"
            className="hover:text-error"
            aria-label={'删除 ' + currentVoice.name}
            disabled={isDeleting}
            onClick={() => onRequestDelete(currentVoice.id)}
          >
            <Trash2 className="size-4" />
          </Button>
        )}
      </div>

      {currentVoice && deleting && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-error/25 bg-error-container/70 px-3 py-2 text-xs text-on-error-container">
          <span className="truncate">确认删除音色「{currentVoice.name}」</span>
          <div className="flex shrink-0 items-center gap-1">
            <Button
              variant="danger"
              size="sm"
              disabled={isDeleting}
              onClick={() => {
                setInspectedId(undefined);
                onConfirmDelete(currentVoice.id);
              }}
            >
              {remoteFailure ? '重试删除' : '确认删除'}
            </Button>
            <Button variant="ghost" size="sm" disabled={isDeleting} onClick={onCancelDelete}>
              取消
            </Button>
          </div>
        </div>
      )}

      {currentVoice && remoteFailure && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-warning/30 bg-warning/10 px-3 py-2 text-xs text-on-surface">
          <p role="alert">远端语音服务未确认删除，仅移除本地记录后音色可能仍保留在远端</p>
          <Button
            variant="outline"
            size="sm"
            disabled={isDeleting}
            onClick={() => {
              setInspectedId(undefined);
              onConfirmDelete(currentVoice.id, { localOnly: true });
            }}
          >
            确认仅移除本地记录
          </Button>
        </div>
      )}
    </div>
  );
}
