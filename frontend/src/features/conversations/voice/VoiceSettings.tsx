// 语音对话配置页：管理 ASR 模型、播报音色、语速、自定义试听台词，以及自有音色导入/导出。

import { useEffect, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Square, Volume2 } from 'lucide-react';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { Select } from '@/shared/components/ui/Select';
import {
  deleteVoice, downloadOnnxVoice, isVoiceSelectionError, previewVoice, useVoiceConfiguration, voiceConfigurationKey,
} from './api';
import {
  normalizeVoiceSpeed, normalizeVoiceTransportMode, resolveVoiceSelection, useVoicePreferences, VOICE_SPEED_OPTIONS, VOICE_TRANSPORT_OPTIONS, voicePlaybackTarget,
} from './preferences';
import { useVoicePlayback } from './useVoicePlayback';
import { useVoiceSample } from './useVoiceSample';
import { VoiceEnrollmentSection } from './VoiceEnrollmentSection';
import { VoiceOnnxImportSection } from './VoiceOnnxImportSection';
import { VoiceProfileList } from './VoiceProfileList';

const cardClass = 'overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]';
const cardHeaderClass = 'border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs font-semibold tracking-wide text-slate-600';
const rowClass = 'grid min-w-0 gap-2.5 px-5 py-4 md:grid-cols-[minmax(0,1fr)_minmax(0,22rem)] md:items-center md:gap-x-6';
const titleClass = 'text-sm font-medium text-slate-900';
const helpClass = 'mt-0.5 text-xs leading-5 text-slate-500';

export function VoiceSettings({ accountId, onOpenModels }: { accountId: number; onOpenModels: () => void }) {
  const queryClient = useQueryClient();
  const query = useVoiceConfiguration(accountId, { pollPending: true });
  const config = query.data;
  const preference = useVoicePreferences((state) => state.byAccount[accountId]);
  const select = useVoicePreferences((state) => state.select);
  const { asrId, voiceId, speed: resolvedSpeed, transportMode: resolvedTransport } = resolveVoiceSelection(config, preference);
  const speed = normalizeVoiceSpeed(resolvedSpeed);
  const transportMode = normalizeVoiceTransportMode(resolvedTransport);
  const { playingKey, error: playbackError, play, stopPlayback, unlockPlayback } = useVoicePlayback();
  const audio = useVoiceSample();
  const [deleteId, setDeleteId] = useState<string>();
  const [downloadError, setDownloadError] = useState<string>();
  const [previewText, setPreviewText] = useState('');
  const recording = audio.phase === 'recording';
  const previewDisabled = recording || audio.phase === 'opening';

  const refresh = () => queryClient.invalidateQueries({ queryKey: voiceConfigurationKey(accountId) });
  const removeProfile = useMutation({
    mutationFn: deleteVoice,
    onSuccess: () => {
      setDeleteId(undefined);
      void refresh();
    },
  });

  useEffect(() => {
    if (!config) return;
    const next: { asrId?: string; voiceId?: string } = {};
    if (!preference?.asrId && asrId) next.asrId = asrId;
    if (!preference?.voiceId && voiceId) next.voiceId = voiceId;
    if (next.asrId || next.voiceId) {
      select(accountId, next);
    }
  }, [accountId, asrId, config, preference?.asrId, preference?.voiceId, select, voiceId]);

  useEffect(() => {
    if (!playingKey || voicePlaybackTarget(config, playingKey)) return;
    let cancelled = false;
    queueMicrotask(() => { if (!cancelled) stopPlayback(); });
    return () => { cancelled = true; };
  }, [config, playingKey, stopPlayback]);

  function togglePreview(id: string) {
    if (playingKey === id) {
      stopPlayback();
      return;
    }
    const target = voicePlaybackTarget(config, id);
    if (!target) return;
    const customText = previewText.trim();
    unlockPlayback();
    play(id, async (signal) => {
      try {
        return await previewVoice({ ...target, speed, ...(customText ? { text: customText } : {}) }, signal);
      } catch (error) {
        if (!signal.aborted && isVoiceSelectionError(error)) void refresh();
        throw error;
      }
    }, speed);
  }

  async function handleDownload(id: string, name: string) {
    setDownloadError(undefined);
    try {
      await downloadOnnxVoice(id, name);
    } catch (error) {
      setDownloadError(error instanceof Error ? error.message : '下载音色包失败');
    }
  }

  if (query.isPending) {
    return (
      <p role="status" className="rounded-xl border border-slate-200/80 bg-white px-5 py-8 text-center text-sm text-slate-500">
        正在读取语音配置…
      </p>
    );
  }
  if (!config) {
    return (
      <div role="alert" className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-200 bg-red-50/70 px-4 py-3 text-sm text-red-700">
        <span>{query.error?.message ?? '无法读取语音配置'}</span>
        <Button size="sm" variant="outline" onClick={() => void query.refetch()}>重试</Button>
      </div>
    );
  }

  const remoteDeleteFailed = removeProfile.error instanceof ApiError && removeProfile.error.code === 'VOICE_REMOTE_DELETE_FAILED';
  const systemVoiceId = config.system_voices.find(({ id }) => id === voiceId)?.id;

  return (
    <div className="space-y-4">
      {(!config.asr_models.length || (!config.tts_models.length && !config.system_voices.length)) && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-200/90 bg-amber-50/80 px-4 py-3">
          <div>
            <h3 className="text-sm font-medium text-amber-950">语音模型未配置完整</h3>
            <p className="mt-0.5 text-xs text-amber-800">请先在「模型」标签页启用语音识别与语音合成模型</p>
          </div>
          <Button size="sm" variant="outline" onClick={onOpenModels}>查看模型列表</Button>
        </div>
      )}

      <section className={cardClass} aria-labelledby="voice-dialogue-heading">
        <h2 id="voice-dialogue-heading" className={cardHeaderClass}>语音对话配置</h2>
        <div className="divide-y divide-slate-100">
          <div className={rowClass}>
            <div>
              <label htmlFor="voice-recognition-model" className={titleClass}>语音识别模型</label>
              <p id="voice-recognition-help" className={helpClass}>用于转写聊天中的语音输入</p>
            </div>
            <Select
              id="voice-recognition-model"
              ariaDescribedBy="voice-recognition-help"
              value={asrId ?? ''}
              placeholder={config.asr_models.length ? '请选择识别模型' : '尚未配置'}
              options={config.asr_models.map(({ id, label, is_free }) => ({
                value: id,
                label,
                badge: is_free ? '免费' : undefined,
              }))}
              onValueChange={(value) => select(accountId, { asrId: value })}
              disabled={!config.asr_models.length}
            />
          </div>

          <div className={rowClass}>
            <div>
              <label htmlFor="voice-playback-speed" className={titleClass}>播报语速</label>
              <p id="voice-playback-speed-help" className={helpClass}>调整语音播报快慢</p>
            </div>
            <Select
              id="voice-playback-speed"
              ariaDescribedBy="voice-playback-speed-help"
              value={String(speed)}
              options={VOICE_SPEED_OPTIONS.map((item) => ({ value: item.value, label: item.label }))}
              onValueChange={(value) => select(accountId, { speed: normalizeVoiceSpeed(Number(value)) })}
            />
          </div>

          <div className={rowClass}>
            <div>
              <label htmlFor="voice-transport-mode" className={titleClass}>通话传输通道</label>
              <p id="voice-transport-mode-help" className={helpClass}>WebRTC 提供更低延迟与更好回声消除，异常时自动回退兼容通道</p>
            </div>
            <Select
              id="voice-transport-mode"
              ariaDescribedBy="voice-transport-mode-help"
              value={transportMode}
              options={VOICE_TRANSPORT_OPTIONS.map((item) => ({ value: item.value, label: item.label }))}
              onValueChange={(value) => select(accountId, { transportMode: normalizeVoiceTransportMode(value) })}
            />
          </div>

          <div className={rowClass}>
            <div>
              <label htmlFor="voice-preview-text" className={titleClass}>试听台词</label>
              <p id="voice-preview-text-help" className={helpClass}>留空时使用默认欢迎语</p>
            </div>
            <input
              id="voice-preview-text"
              type="text"
              maxLength={300}
              placeholder="输入任意句子测试音色效果"
              value={previewText}
              onChange={(event) => setPreviewText(event.target.value)}
              className="h-9 w-full rounded-lg border border-slate-200 bg-white px-3 text-sm text-slate-900 placeholder:text-slate-400 focus:border-blue-500 focus:outline-none focus:ring-2 focus:ring-blue-500/20"
            />
          </div>

          <div className={rowClass + ' md:items-start'}>
            <div>
              <h3 id="voice-profiles-title" className={titleClass}>播报音色</h3>
              <p className={helpClass}>选择助手朗读回复时使用的系统音色或个人音色</p>
            </div>
            <div className="min-w-0 space-y-2">
              {config.system_voices.length > 0 && (
                <div className="flex items-center gap-1.5">
                  <Select
                    ariaLabel="系统音色"
                    className="min-w-0 flex-1"
                    value={systemVoiceId ?? ''}
                    placeholder="选择系统音色"
                    options={config.system_voices.map(({ id, label, is_free }) => ({
                      value: id,
                      label,
                      badge: is_free ? '免费' : undefined,
                    }))}
                    onValueChange={(value) => select(accountId, { voiceId: value })}
                  />
                  {systemVoiceId && (
                    <Button
                      variant="ghost" size="icon"
                      aria-label={playingKey === systemVoiceId ? '停止试听系统音色' : '试听系统音色'}
                      disabled={previewDisabled}
                      onClick={() => togglePreview(systemVoiceId)}
                    >
                      {playingKey === systemVoiceId ? <Square className="size-3.5" /> : <Volume2 className="size-4" />}
                    </Button>
                  )}
                </div>
              )}
              <VoiceProfileList
                config={config}
                selectedVoiceId={voiceId}
                playingKey={playingKey}
                previewDisabled={previewDisabled}
                deleteId={deleteId}
                isDeleting={removeProfile.isPending}
                remoteDeleteFailed={remoteDeleteFailed}
                deletingVoiceId={removeProfile.variables?.voice_id}
                onSelect={(id) => select(accountId, { voiceId: id })}
                onTogglePreview={togglePreview}
                onDownload={(id, name) => void handleDownload(id, name)}
                onRequestDelete={(id) => { removeProfile.reset(); setDeleteId(id); }}
                onCancelDelete={() => { setDeleteId(undefined); removeProfile.reset(); }}
                onConfirmDelete={(id, options) => {
                  if (playingKey === id) stopPlayback();
                  removeProfile.mutate(options?.localOnly ? { voice_id: id, local_only: true } : { voice_id: id });
                }}
              />
              {playbackError && <p role="alert" className="mt-2 text-xs text-red-700">{playbackError}</p>}
              {downloadError && <p role="alert" className="mt-2 text-xs text-red-700">{downloadError}</p>}
              {removeProfile.error && !remoteDeleteFailed && <p role="alert" className="mt-2 text-xs text-red-700">{removeProfile.error.message}</p>}
            </div>
          </div>
        </div>
      </section>

      <VoiceOnnxImportSection
        onImported={(voice) => {
          select(accountId, { voiceId: voice.id });
          void refresh();
        }}
      />

      {config.tts_models.length > 0 && (
        <VoiceEnrollmentSection
          ttsModels={config.tts_models}
          audio={audio}
          onStopPlayback={stopPlayback}
          onEnrolled={(voice) => {
            select(accountId, { voiceId: voice.id });
            void refresh();
          }}
        />
      )}
    </div>
  );
}
