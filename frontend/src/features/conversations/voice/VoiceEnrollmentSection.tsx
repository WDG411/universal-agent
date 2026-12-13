// 私有音色复刻表单子组件：承载录音/上传样本、朗读参考文案、模型选择与创建提交，与语音对话配置解耦。

import { useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { BookOpen, Mic, RefreshCw, Square, Upload } from 'lucide-react';
import { pickBestModel } from '@/features/models/autoSelect';
import type { VoiceModelOption, VoiceProfile } from '@/protocol/voice';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { Select } from '@/shared/components/ui/Select';
import { enrollVoice } from './api';
import { SAMPLE_READING_SCRIPTS } from './sampleScripts';
import type { useVoiceSample } from './useVoiceSample';

const cardClass = 'overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]';
const cardHeaderClass = 'border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs font-semibold tracking-wide text-slate-600';
const rowClass = 'grid min-w-0 gap-2.5 px-5 py-4 md:grid-cols-[minmax(0,1fr)_minmax(0,22rem)] md:items-center md:gap-x-6';
const titleClass = 'text-sm font-medium text-slate-900';
const helpClass = 'mt-0.5 text-xs leading-5 text-slate-500';

interface VoiceEnrollmentSectionProps {
  ttsModels: VoiceModelOption[];
  audio: ReturnType<typeof useVoiceSample>;
  onStopPlayback: () => void;
  onEnrolled: (voice: VoiceProfile) => void;
}

export function VoiceEnrollmentSection({
  ttsModels,
  audio,
  onStopPlayback,
  onEnrolled,
}: VoiceEnrollmentSectionProps) {
  const [name, setName] = useState('我的声音');
  const [ttsId, setTtsId] = useState('');
  const [confirmed, setConfirmed] = useState(false);
  const [scriptIndex, setScriptIndex] = useState(0);

  const currentScript = SAMPLE_READING_SCRIPTS[scriptIndex] ?? SAMPLE_READING_SCRIPTS[0];
  const ttsModel = ttsModels.find(({ id }) => id === ttsId)?.id ?? pickBestModel(ttsModels)?.id;
  const recording = audio.phase === 'recording';

  const createProfile = useMutation({
    mutationFn: ({ modelId, voiceName, sample }: { modelId: string; voiceName: string; sample: Blob }) =>
      enrollVoice(modelId, voiceName, sample),
    onSuccess: (voice) => {
      audio.clear();
      setConfirmed(false);
      onEnrolled(voice);
    },
  });

  const canEditSample = audio.phase === 'idle' && !createProfile.isPending;

  function create() {
    if (!canEditSample || !ttsModel || !audio.sample || !name.trim() || !confirmed) return;
    createProfile.mutate({ modelId: ttsModel, voiceName: name.trim(), sample: audio.sample });
  }

  return (
    <section className={cardClass} aria-labelledby="voice-enrollment-title">
      <h2 id="voice-enrollment-title" className={cardHeaderClass}>复刻我的声音</h2>
      {!ttsModel ? (
        <p className="px-5 py-6 text-center text-sm text-slate-500">启用支持音色复刻的模型后即可创建个人音色</p>
      ) : (
        <form className="divide-y divide-slate-100" onSubmit={(event) => { event.preventDefault(); create(); }}>
          <div className={rowClass}>
            <div>
              <h3 className={titleClass}>声音样本</h3>
              <p className={helpClass}>在安静环境自然朗读，推荐 10–20 秒，最长 60 秒</p>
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
                    onStopPlayback();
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
                      onStopPlayback();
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
                建议距离麦克风 20–30 厘米，吐字清晰、语调平稳，避免背景杂音与突然停顿
              </p>
            </div>
          </div>

          <div className={rowClass}>
            <div>
              <label htmlFor="voice-enrollment-name" className={titleClass}>音色名称</label>
              <p className={helpClass}>用于区分你的不同个人音色</p>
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
              <p className={helpClass}>复刻音色将绑定至所选百炼合成模型</p>
            </div>
            <Select
              id="voice-enrollment-model"
              value={ttsModel}
              options={ttsModels.map(({ id, label }) => ({ value: id, label }))}
              onValueChange={setTtsId}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-4 px-5 py-4">
            <label className="flex max-w-xl cursor-pointer items-start gap-2 text-xs leading-5 text-slate-600">
              <input
                className="mt-0.5 shrink-0 accent-blue-600"
                type="checkbox"
                checked={confirmed}
                onChange={(event) => setConfirmed(event.target.checked)}
              />
              这是我自己的声音，我同意将样本发送给阿里云百炼用于音色复刻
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
  );
}
