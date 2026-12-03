import { useEffect, useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { BookOpen, Mic, RefreshCw, Square, Trash2, Upload, Volume2 } from 'lucide-react';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import {
  deleteVoice, enrollVoice, isVoiceSelectionError, previewVoice, useVoiceConfiguration, voiceConfigurationKey,
} from './api';
import { isVoiceAvailable, resolveVoiceSelection, useVoicePreferences, voicePlaybackTarget } from './preferences';
import { SAMPLE_READING_SCRIPTS } from './sampleScripts';
import { useVoicePlayback } from './useVoicePlayback';
import { useVoiceSample } from './useVoiceSample';

const cardClass = 'overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]';
const cardHeaderClass = 'border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs font-semibold tracking-wide text-slate-600';
const rowClass = 'grid min-w-0 gap-2.5 px-5 py-4 md:grid-cols-[minmax(0,1fr)_minmax(0,22rem)] md:items-center md:gap-x-6';
const titleClass = 'text-sm font-medium text-slate-900';
const helpClass = 'mt-0.5 text-xs leading-5 text-slate-500';
const selectClass =
  'h-9 w-full rounded-lg border border-slate-200 bg-white px-2.5 text-sm text-slate-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/35 disabled:bg-slate-50 disabled:text-slate-500';

export function VoiceSettings({ accountId, onOpenModels }: { accountId: number; onOpenModels: () => void }) {
  const queryClient = useQueryClient();
  const query = useVoiceConfiguration(accountId);
  const config = query.data;
  const preference = useVoicePreferences((state) => state.byAccount[accountId]);
  const select = useVoicePreferences((state) => state.select);
  const { asrId, voiceId } = resolveVoiceSelection(config, preference);
  const { playingKey, error: playbackError, play, stopPlayback, unlockPlayback } = useVoicePlayback();
  const audio = useVoiceSample();
  const [name, setName] = useState('我的声音');
  const [ttsId, setTtsId] = useState('');
  const [confirmed, setConfirmed] = useState(false);
  const [deleteId, setDeleteId] = useState<string>();
  const [scriptIndex, setScriptIndex] = useState(0);
  const currentScript = SAMPLE_READING_SCRIPTS[scriptIndex] ?? SAMPLE_READING_SCRIPTS[0];
  const ttsModel = config?.tts_models.find(({ id }) => id === ttsId)?.id ?? config?.tts_models[0]?.id;
  const recording = audio.phase === 'recording';

  const refresh = () => queryClient.invalidateQueries({ queryKey: voiceConfigurationKey(accountId) });
  const createProfile = useMutation({
    mutationFn: ({ modelId, voiceName, sample }: { modelId: string; voiceName: string; sample: Blob }) =>
      enrollVoice(modelId, voiceName, sample),
    onSuccess: (voice) => {
      select(accountId, { voiceId: voice.id });
      audio.clear();
      setConfirmed(false);
      void refresh();
    },
  });
  const removeProfile = useMutation({
    mutationFn: deleteVoice,
    onSuccess: () => {
      setDeleteId(undefined);
      void refresh();
    },
  });
  const canEditSample = audio.phase === 'idle' && !createProfile.isPending;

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
    unlockPlayback();
    play(id, async (signal) => {
      try {
        return await previewVoice(target, signal);
      } catch (error) {
        if (!signal.aborted && isVoiceSelectionError(error)) void refresh();
        throw error;
      }
    });
  }

  function create() {
    if (!canEditSample || !ttsModel || !audio.sample || !name.trim() || !confirmed) return;
    createProfile.mutate({ modelId: ttsModel, voiceName: name.trim(), sample: audio.sample });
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
            <p className="mt-0.5 text-xs text-amber-800">请先在「模型」标签页添加或启用 DashScope 的语音识别与语音合成模型。</p>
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
              <p id="voice-recognition-help" className={helpClass}>用于转写聊天中的语音输入。</p>
            </div>
            <select
              id="voice-recognition-model"
              aria-describedby="voice-recognition-help"
              className={selectClass}
              value={asrId ?? ''}
              onChange={(event) => select(accountId, { asrId: event.target.value })}
              disabled={!config.asr_models.length}
            >
              {!asrId && <option value="" disabled>{config.asr_models.length ? '请选择识别模型' : '尚未配置'}</option>}
              {config.asr_models.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
            </select>
          </div>

          <div className={rowClass + ' md:items-start'}>
            <div>
              <h3 id="voice-profiles-title" className={titleClass}>播报音色</h3>
              <p className={helpClass}>选择助手朗读回复时使用的系统音色或个人音色。</p>
            </div>
            <div className="min-w-0 space-y-2">
              {config.system_voices.length > 0 && (
                <div className="flex items-center gap-1.5">
                  <select
                    aria-label="系统音色"
                    className={selectClass + ' min-w-0'}
                    value={systemVoiceId ?? ''}
                    onChange={(event) => select(accountId, { voiceId: event.target.value })}
                  >
                    <option value="" disabled>选择系统音色</option>
                    {config.system_voices.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
                  </select>
                  {systemVoiceId && (
                    <Button
                      variant="ghost" size="icon"
                      aria-label={playingKey === systemVoiceId ? '停止试听系统音色' : '试听系统音色'}
                      disabled={recording || audio.phase === 'opening'}
                      onClick={() => togglePreview(systemVoiceId)}
                    >
                      {playingKey === systemVoiceId ? <Square className="size-3.5" /> : <Volume2 className="size-4" />}
                    </Button>
                  )}
                </div>
              )}
              {!config.voices.length ? (
                !config.system_voices.length && (
                  <p className="rounded-lg border border-dashed border-slate-200 bg-slate-50/70 px-3.5 py-3 text-center text-xs text-slate-500">
                    尚未创建个人音色，可在下方录制或上传样本创建
                  </p>
                )
              ) : (
                <fieldset className="min-w-0 space-y-2">
                  <legend className="sr-only">选择播报音色</legend>
                  {config.voices.map((voice) => {
                    const available = isVoiceAvailable(voice, config);
                    const selected = voiceId === voice.id;
                    const deleting = deleteId === voice.id;
                    const previewing = playingKey === voice.id;
                    const remoteFailure = deleting && remoteDeleteFailed && removeProfile.variables?.voice_id === voice.id;
                    const modelLabel = config.tts_models.find((model) => model.id === voice.model_id)?.label;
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
                            onChange={() => select(accountId, { voiceId: voice.id })}
                          />
                          <span className="min-w-0">
                            <span className="block truncate text-sm font-medium text-slate-900" title={voice.name}>{voice.name}</span>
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
                            disabled={recording || audio.phase === 'opening'}
                            onClick={() => togglePreview(voice.id)}
                          >
                            {previewing ? <Square className="size-3.5" /> : <Volume2 className="size-4" />}
                          </Button>
                        )}
                        {deleting ? (
                          <div className="flex shrink-0 items-center gap-1">
                            <Button
                              variant="danger"
                              size="sm"
                              disabled={removeProfile.isPending}
                              onClick={() => {
                                if (previewing) stopPlayback();
                                removeProfile.mutate({ voice_id: voice.id });
                              }}
                            >
                              {remoteFailure ? '重试删除' : '确认删除'}
                            </Button>
                            <Button variant="ghost" size="sm" disabled={removeProfile.isPending} onClick={() => { setDeleteId(undefined); removeProfile.reset(); }}>
                              取消
                            </Button>
                          </div>
                        ) : (
                          <Button
                            variant="ghost"
                            size="icon"
                            className="hover:text-red-700"
                            aria-label={'删除 ' + voice.name}
                            disabled={removeProfile.isPending}
                            onClick={() => { removeProfile.reset(); setDeleteId(voice.id); }}
                          >
                            <Trash2 className="size-4" />
                          </Button>
                        )}
                        {remoteFailure && (
                          <div className="mt-1 flex basis-full flex-wrap items-center justify-between gap-2 rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-950">
                            <p role="alert">百炼未确认删除。仅移除本地记录后，音色可能仍保留在百炼。</p>
                            <Button variant="outline" size="sm" disabled={removeProfile.isPending} onClick={() => removeProfile.mutate({ voice_id: voice.id, local_only: true })}>
                              确认仅移除本地记录
                            </Button>
                          </div>
                        )}
                      </div>
                    );
                  })}
                </fieldset>
              )}
              {playbackError && <p role="alert" className="mt-2 text-xs text-red-700">{playbackError}</p>}
              {removeProfile.error && !remoteDeleteFailed && <p role="alert" className="mt-2 text-xs text-red-700">{removeProfile.error.message}</p>}
            </div>
          </div>
        </div>
      </section>

      <section className={cardClass} aria-labelledby="voice-enrollment-title">
        <h2 id="voice-enrollment-title" className={cardHeaderClass}>复刻我的声音</h2>
        {!ttsModel ? (
          <p className="px-5 py-6 text-center text-sm text-slate-500">启用支持音色复刻的模型后即可创建个人音色。</p>
        ) : (
          <form className="divide-y divide-slate-100" onSubmit={(event) => { event.preventDefault(); create(); }}>
            <div className={rowClass}>
              <div>
                <h3 className={titleClass}>声音样本</h3>
                <p className={helpClass}>在安静环境自然朗读，推荐 10–20 秒，最长 60 秒。</p>
              </div>
              <div className="min-w-0 space-y-1.5">
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    variant={recording ? 'danger' : 'outline'}
                    size="sm"
                    disabled={!recording && !canEditSample}
                    onClick={() => {
                      if (recording) {
                        audio.stopRecording();
                        return;
                      }
                      setConfirmed(false);
                      stopPlayback();
                      void audio.startRecording();
                    }}
                  >
                    {recording ? <Square className="size-3.5" /> : <Mic className="size-3.5" />}
                    {recording ? '结束录音' : audio.phase === 'opening' ? '等待麦克风' : '录制样本'}
                  </Button>
                  <label className="relative inline-flex">
                    <input
                      type="file"
                      accept="audio/*,.wav,.mp3,.m4a,.webm"
                      disabled={!canEditSample}
                      className="peer sr-only"
                      aria-label="上传音频"
                      onChange={(event) => {
                        const file = event.target.files?.[0];
                        event.target.value = '';
                        if (!file) return;
                        setConfirmed(false);
                        stopPlayback();
                        void audio.prepare(file);
                      }}
                    />
                    <span className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-slate-200/90 bg-white px-3 text-xs font-medium text-slate-700 shadow-[0_1px_2px_rgba(15,23,42,0.03)] transition-colors hover:border-slate-300 hover:bg-slate-50 peer-focus-visible:outline-2 peer-focus-visible:outline-blue-600 peer-disabled:cursor-not-allowed peer-disabled:opacity-50">
                      <Upload aria-hidden="true" className="size-3.5" /> 上传音频
                    </span>
                  </label>
                </div>
                {recording && <p className="text-xs tabular-nums text-slate-600">已录制 {audio.seconds} 秒</p>}
                {(audio.phase === 'preparing' || audio.sample) && (
                  <p role="status" className="text-xs text-emerald-700">{audio.sample ? '样本已准备好' : '正在处理音频…'}</p>
                )}
                {audio.error && <p role="alert" className="text-xs text-red-700">{audio.error}</p>}
              </div>
            </div>

            <div className="px-5 py-4">
              <div
                className={`rounded-xl border p-4 transition-colors ${
                  recording
                    ? 'border-blue-300 bg-blue-50/60 shadow-[0_1px_3px_rgba(37,99,235,0.08)]'
                    : 'border-slate-200/80 bg-slate-50/70'
                }`}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <BookOpen aria-hidden="true" className={`size-4 ${recording ? 'text-blue-600' : 'text-slate-500'}`} />
                    <span className="text-xs font-semibold text-slate-800">
                      {recording ? '请按自然语速朗读以下参考文本' : '参考朗读文本'}
                    </span>
                    <span className="rounded-full bg-white px-2 py-0.5 text-[11px] text-slate-500 ring-1 ring-slate-200/80">
                      {currentScript.label} · {currentScript.durationHint}
                    </span>
                  </div>
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={recording}
                    onClick={() => setScriptIndex((index) => (index + 1) % SAMPLE_READING_SCRIPTS.length)}
                  >
                    <RefreshCw aria-hidden="true" className="size-3.5" /> 换一段
                  </Button>
                </div>
                <p className="mt-2.5 text-sm leading-7 text-slate-800 select-text">
                  {currentScript.text}
                </p>
                <p className="mt-2 text-[11px] leading-5 text-slate-500">
                  建议距离麦克风 20–30 厘米，吐字清晰、语调平稳，避免背景杂音与突然停顿。
                </p>
              </div>
            </div>

            <div className={rowClass}>
              <div>
                <label htmlFor="voice-enrollment-name" className={titleClass}>音色名称</label>
                <p className={helpClass}>用于区分你的不同个人音色。</p>
              </div>
              <Input
                id="voice-enrollment-name"
                className="rounded-lg"
                maxLength={64}
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </div>

            <div className={rowClass}>
              <div>
                <label htmlFor="voice-enrollment-model" className={titleClass}>语音合成模型</label>
                <p className={helpClass}>复刻音色将绑定至所选百炼合成模型。</p>
              </div>
              <select
                id="voice-enrollment-model"
                className={selectClass}
                value={ttsModel}
                onChange={(event) => setTtsId(event.target.value)}
              >
                {config.tts_models.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
              </select>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-4 px-5 py-4">
              <label className="flex max-w-xl cursor-pointer items-start gap-2 text-xs leading-5 text-slate-600">
                <input
                  className="mt-0.5 shrink-0 accent-blue-600"
                  type="checkbox"
                  checked={confirmed}
                  onChange={(event) => setConfirmed(event.target.checked)}
                />
                这是我自己的声音，我同意将样本发送给阿里云百炼用于音色复刻。
              </label>
              <div className="shrink-0 text-right">
                <Button type="submit" variant="primary" size="sm" disabled={!canEditSample || !confirmed || !audio.sample || !name.trim()}>
                  {createProfile.isPending ? '正在创建…' : '创建音色'}
                </Button>
                {createProfile.error && <p role="alert" className="mt-1.5 text-xs text-red-700">{createProfile.error.message}</p>}
              </div>
            </div>
          </form>
        )}
      </section>
    </div>
  );
}
