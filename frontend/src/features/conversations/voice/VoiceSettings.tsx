import { useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Mic, Square, Trash2, Volume2 } from 'lucide-react';
import { Link, useLocation } from 'react-router-dom';
import { voiceConfigKey, type VoiceConfiguration } from '@/protocol/voice';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { deleteVoice, enrollVoice } from './api';
import { isVoiceAvailable } from './preferences';
import { useVoiceSample } from './useVoiceSample';

interface VoiceSettingsProps {
  config?: VoiceConfiguration;
  loadError: string | undefined;
  loading: boolean;
  asrId?: string;
  voiceId?: string;
  previewId?: string;
  playbackError?: string;
  onAsrChange: (id: string) => void;
  onVoiceChange: (id: string) => void;
  onPreview: (id: string) => void;
  onClose: () => void;
}

const fieldClass = 'mt-1 w-full rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-sm text-slate-800';

export function VoiceSettings({
  config, loadError, loading, asrId, voiceId, previewId, playbackError, onAsrChange, onVoiceChange, onPreview, onClose,
}: VoiceSettingsProps) {
  const queryClient = useQueryClient();
  const location = useLocation();
  const audio = useVoiceSample();
  const [name, setName] = useState('我的声音');
  const [ttsId, setTtsId] = useState('');
  const [confirmed, setConfirmed] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState<string>();
  const ttsModel = config?.tts_models.find(({ id }) => id === ttsId)?.id ?? config?.tts_models[0]?.id;
  const createProfile = useMutation({
    mutationFn: ({ modelId, voiceName, sample }: { modelId: string; voiceName: string; sample: Blob }) => enrollVoice(modelId, voiceName, sample),
    onSuccess: (voice) => {
      onVoiceChange(voice.id);
      audio.clear();
      setConfirmed(false);
      void queryClient.invalidateQueries({ queryKey: voiceConfigKey });
    },
  });
  const removeProfile = useMutation({
    mutationFn: deleteVoice,
    onSuccess: () => {
      setConfirmDelete(undefined);
      void queryClient.invalidateQueries({ queryKey: voiceConfigKey });
    },
  });
  const recording = audio.phase === 'recording';
  const canEditSample = audio.phase === 'idle' && !createProfile.isPending;

  function create() {
    if (!ttsModel || !audio.sample || !name.trim() || !confirmed) return;
    createProfile.mutate({ modelId: ttsModel, voiceName: name.trim(), sample: audio.sample });
  }

  return (
    <DialogRoot open onOpenChange={(open) => { if (!open) onClose(); }}>
      <DialogContent
        title="语音设置"
        description="选择识别模型和助手播报时使用的个人音色。"
        className="max-h-[90dvh] w-[calc(100%-2rem)] overflow-y-auto"
      >
        {loading && <p role="status" className="text-sm text-slate-600">正在读取语音配置…</p>}
        {loadError && <p role="alert" className="text-sm text-red-700">{loadError}</p>}
        {config && (
          <div className="space-y-4">
            {(!config.asr_models.length || !config.tts_models.length) && (
              <p className="rounded-lg bg-amber-50 p-2.5 text-sm text-amber-900">
                请在 <Link to="/settings" state={{ returnTo: location.pathname }} className="font-semibold underline">模型设置</Link> 中添加 DashScope 的语音识别和语音合成模型。
              </p>
            )}
            <label className="block text-xs font-medium text-slate-700">
              语音识别模型
              <select className={fieldClass} value={asrId ?? ''} onChange={(event) => onAsrChange(event.target.value)} disabled={!config.asr_models.length}>
                {!asrId && <option value="" disabled>{config.asr_models.length ? '请选择识别模型' : '尚未配置'}</option>}
                {config.asr_models.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
              </select>
            </label>
            <fieldset className="space-y-2">
              <legend className="mb-2 text-xs font-medium text-slate-700">播报音色</legend>
              {!config.voices.length && <p className="text-sm text-slate-500">请先创建个人音色。</p>}
              {config.voices.map((voice) => {
                const available = isVoiceAvailable(voice, config);
                const previewing = previewId === voice.id;
                const deleting = confirmDelete === voice.id;
                const remoteFailure = deleting && removeProfile.variables?.voice_id === voice.id
                  && removeProfile.error instanceof ApiError && removeProfile.error.code === 'VOICE_REMOTE_DELETE_FAILED';
                return (
                  <div key={voice.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-slate-200 px-2.5 py-1.5">
                    <label className="flex min-w-0 flex-1 items-center gap-2 text-sm text-slate-800">
                      <input type="radio" name="voice-profile" checked={voiceId === voice.id} disabled={!available} onChange={() => onVoiceChange(voice.id)} />
                      <span className="truncate">{voice.name}</span>
                      {!available && <span className="shrink-0 text-xs text-slate-500">{voice.status === 'pending' ? '处理中' : voice.status === 'failed' ? '创建失败' : '模型不可用'}</span>}
                    </label>
                    {available && (
                      <Button variant="ghost" size="icon" className="size-7" aria-label={previewing ? `停止试听${voice.name}` : `试听${voice.name}`} disabled={recording || audio.phase === 'opening'} onClick={() => onPreview(voice.id)}>
                        {previewing ? <Square className="size-3.5" /> : <Volume2 className="size-3.5" />}
                      </Button>
                    )}
                    {deleting ? (
                      <div className="flex gap-1">
                        <Button variant="danger" size="sm" disabled={removeProfile.isPending} onClick={() => removeProfile.mutate({ voice_id: voice.id })}>
                          {remoteFailure ? '重试删除' : '确认删除'}
                        </Button>
                        <Button variant="ghost" size="sm" disabled={removeProfile.isPending} onClick={() => { setConfirmDelete(undefined); removeProfile.reset(); }}>取消</Button>
                      </div>
                    ) : (
                      <Button variant="ghost" size="icon" className="size-7" aria-label={`删除${voice.name}`} disabled={removeProfile.isPending} onClick={() => { removeProfile.reset(); setConfirmDelete(voice.id); }}>
                        <Trash2 className="size-3.5" />
                      </Button>
                    )}
                    {remoteFailure && (
                      <div className="basis-full space-y-2 rounded-md bg-amber-50 p-2 text-xs text-amber-900">
                        <p role="alert">百炼未确认删除。仅移除本地记录后，这个音色可能仍保留在百炼。</p>
                        <Button
                          variant="outline" size="sm"
                          onClick={() => removeProfile.mutate({ voice_id: voice.id, local_only: true })}
                        >
                          确认仅移除本地记录
                        </Button>
                      </div>
                    )}
                  </div>
                );
              })}
            </fieldset>
            {playbackError && <p role="alert" className="text-xs text-red-700">{playbackError}</p>}
            {removeProfile.error && !(removeProfile.error instanceof ApiError && removeProfile.error.code === 'VOICE_REMOTE_DELETE_FAILED')
              && <p role="alert" className="text-xs text-red-700">{removeProfile.error.message}</p>}
            {config.tts_models.length > 0 && (
              <form className="space-y-2.5 border-t border-slate-200 pt-4" onSubmit={(event) => { event.preventDefault(); create(); }}>
                <h3 className="text-sm font-semibold text-slate-900">复刻我的声音</h3>
                <div className="grid gap-2 sm:grid-cols-2">
                  <label className="text-xs font-medium text-slate-700">
                    音色名称
                    <input className={fieldClass} maxLength={64} value={name} onChange={(event) => setName(event.target.value)} />
                  </label>
                  <label className="text-xs font-medium text-slate-700">
                    语音合成模型
                    <select className={fieldClass} value={ttsModel ?? ''} onChange={(event) => setTtsId(event.target.value)}>
                      {config.tts_models.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
                    </select>
                  </label>
                </div>
                <p className="text-xs leading-relaxed text-slate-600">在安静环境中自然朗读，推荐 10–20 秒，最多 60 秒。</p>
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    type="button" variant="secondary" size="sm" disabled={!recording && !canEditSample}
                    onClick={() => {
                      if (recording) audio.stopRecording();
                      else {
                        setConfirmed(false);
                        if (previewId) onPreview(previewId);
                        void audio.startRecording();
                      }
                    }}
                  >
                    {recording ? <Square className="size-3.5" /> : <Mic className="size-3.5" />}
                    {recording ? '结束录音' : audio.phase === 'opening' ? '等待麦克风' : '录制样本'}
                  </Button>
                  <label className="text-xs font-medium text-slate-700">
                    上传音频
                    <input
                      type="file" accept="audio/*,.wav,.mp3,.m4a,.webm" disabled={!canEditSample}
                      className="block max-w-44 text-xs text-slate-600 file:mr-2 file:rounded-md file:border-0 file:bg-slate-100 file:p-1"
                      onChange={(event) => {
                        const file = event.target.files?.[0];
                        event.target.value = '';
                        if (file) {
                          setConfirmed(false);
                          void audio.prepare(file);
                        }
                      }}
                    />
                  </label>
                </div>
                {recording && <p className="text-xs tabular-nums text-slate-600">已录制 {audio.seconds} 秒</p>}
                {(audio.phase === 'preparing' || audio.sample) && <p role="status" className="text-xs text-slate-600">{audio.sample ? '样本已准备好' : '正在处理音频…'}</p>}
                {audio.error && <p role="alert" className="text-xs text-red-700">{audio.error}</p>}
                {createProfile.error && <p role="alert" className="text-xs text-red-700">{createProfile.error.message}</p>}
                <label className="flex items-start gap-2 text-xs leading-relaxed text-slate-700">
                  <input className="mt-0.5" type="checkbox" checked={confirmed} onChange={(event) => setConfirmed(event.target.checked)} />
                  这是我自己的声音，我同意将样本发送给阿里云百炼用于音色复刻。
                </label>
                <Button type="submit" variant="brand" size="sm" disabled={!canEditSample || !confirmed || !audio.sample || !name.trim()}>
                  {createProfile.isPending ? '正在创建…' : '创建音色'}
                </Button>
              </form>
            )}
          </div>
        )}
      </DialogContent>
    </DialogRoot>
  );
}
