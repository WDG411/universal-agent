// 自有音色模型包导入卡片：支持实时上传进度条（上传百分比 → 服务端校验落库）与文件体积展示，兼容 ONNX 与 GPT-SoVITS 权重包。

import { useRef, useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { Upload } from 'lucide-react';
import type { VoiceProfile } from '@/protocol/voice';
import type { UploadProgress } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { importOnnxVoice } from './api';

const cardClass = 'overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]';
const cardHeaderClass = 'border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs font-semibold tracking-wide text-slate-600';
const rowClass = 'grid min-w-0 gap-2.5 px-5 py-4 md:grid-cols-[minmax(0,1fr)_minmax(0,22rem)] md:items-center md:gap-x-6';

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function VoiceOnnxImportSection({
  onImported,
}: {
  onImported: (voice: VoiceProfile) => void;
}) {
  const [name, setName] = useState('');
  const [file, setFile] = useState<File | null>(null);
  const [progress, setProgress] = useState<UploadProgress | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const mutation = useMutation({
    mutationFn: ({ voiceName, archive }: { voiceName: string; archive: File }) => {
      setProgress({ loaded: 0, total: archive.size, percent: 0, phase: 'uploading' });
      return importOnnxVoice(voiceName, archive, setProgress);
    },
    onSuccess: (voice) => {
      setName('');
      setFile(null);
      setProgress(null);
      if (inputRef.current) inputRef.current.value = '';
      onImported(voice);
    },
    onError: () => {
      setProgress(null);
    },
  });

  const canSubmit = Boolean(name.trim() && file && !mutation.isPending);
  const submitLabel = !mutation.isPending
    ? '导入音色'
    : progress?.phase === 'processing'
      ? '正在校验…'
      : `正在上传 ${progress?.percent ?? 0}%`;

  return (
    <section className={cardClass} aria-labelledby="local-onnx-voice-heading">
      <h2 id="local-onnx-voice-heading" className={cardHeaderClass}>导入音色模型</h2>
      <div className="divide-y divide-slate-100">
        <div className={rowClass}>
          <div>
            <label htmlFor="local-onnx-voice-name" className="text-sm font-medium text-slate-900">音色名称</label>
            <p className="mt-0.5 text-xs leading-5 text-slate-500">上传 .zip 音色包（支持 ONNX 或 GPT-SoVITS 权重包）</p>
          </div>
          <input
            id="local-onnx-voice-name"
            type="text"
            maxLength={80}
            placeholder="例如：我的专属音色"
            value={name}
            onChange={(event) => setName(event.target.value)}
            className="h-9 w-full rounded-lg border border-slate-200 bg-white px-3 text-sm text-slate-900 placeholder:text-slate-400 focus:border-blue-500 focus:outline-none focus:ring-2 focus:ring-blue-500/20"
          />
        </div>

        <div className={rowClass}>
          <div>
            <span className="text-sm font-medium text-slate-900">模型压缩包</span>
            <p className="mt-0.5 text-xs leading-5 text-slate-500">
              {file ? `${file.name}（${formatMb(file.size)}）` : '导入后持久化存对象存储，支持随时下载备份'}
            </p>
          </div>
          <div className="space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              <input
                ref={inputRef}
                type="file"
                accept=".zip,application/zip"
                className="hidden"
                onChange={(event) => {
                  const picked = event.target.files?.[0] ?? null;
                  setFile(picked);
                  if (picked && !name.trim()) {
                    setName(picked.name.replace(/\.zip$/i, ''));
                  }
                }}
              />
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={mutation.isPending}
                onClick={() => inputRef.current?.click()}
              >
                <Upload aria-hidden="true" className="size-3.5" />
                {file ? file.name : '选择 .zip 模型包'}
              </Button>
              <Button
                type="button"
                size="sm"
                disabled={!canSubmit}
                onClick={() => {
                  if (!file) return;
                  mutation.mutate({ voiceName: name.trim(), archive: file });
                }}
              >
                {submitLabel}
              </Button>
            </div>

            {mutation.isPending && progress && (
              <div className="space-y-1">
                <div className="flex items-center justify-between text-[11px] text-slate-500">
                  <span>
                    {progress.phase === 'processing'
                      ? '上传完成，正在校验并保存…'
                      : `正在上传 ${progress.percent}%`}
                  </span>
                  {progress.total > 0 && (
                    <span className="tabular-nums">
                      {formatMb(progress.loaded)} / {formatMb(progress.total)}
                    </span>
                  )}
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-100">
                  <div
                    className={`h-full rounded-full transition-[width] duration-150 ${
                      progress.phase === 'processing' ? 'animate-pulse bg-blue-500' : 'bg-blue-600'
                    }`}
                    style={{ width: `${progress.phase === 'processing' ? 100 : Math.max(2, progress.percent)}%` }}
                  />
                </div>
              </div>
            )}
          </div>
        </div>

        {mutation.error && (
          <div className="px-5 py-3">
            <p role="alert" className="text-xs text-red-700">{mutation.error.message}</p>
          </div>
        )}
      </div>
    </section>
  );
}
