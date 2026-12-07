// 本地自有 ONNX 音色模型包导入卡片：上传 Colab 导出的 .zip（含 .onnx 与 tokens.txt）后立即离线可用。

import { useRef, useState } from 'react';
import { useMutation } from '@tanstack/react-query';
import { Upload } from 'lucide-react';
import type { VoiceProfile } from '@/protocol/voice';
import { Button } from '@/shared/components/ui/Button';
import { importOnnxVoice } from './api';

const cardClass = 'overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]';
const cardHeaderClass = 'border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs font-semibold tracking-wide text-slate-600';
const rowClass = 'grid min-w-0 gap-2.5 px-5 py-4 md:grid-cols-[minmax(0,1fr)_minmax(0,22rem)] md:items-center md:gap-x-6';

export function VoiceOnnxImportSection({
  onImported,
}: {
  onImported: (voice: VoiceProfile) => void;
}) {
  const [name, setName] = useState('');
  const [file, setFile] = useState<File | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const mutation = useMutation({
    mutationFn: ({ voiceName, archive }: { voiceName: string; archive: File }) =>
      importOnnxVoice(voiceName, archive),
    onSuccess: (voice) => {
      setName('');
      setFile(null);
      if (inputRef.current) inputRef.current.value = '';
      onImported(voice);
    },
  });

  const canSubmit = Boolean(name.trim() && file && !mutation.isPending);

  return (
    <section className={cardClass} aria-labelledby="local-onnx-voice-heading">
      <h2 id="local-onnx-voice-heading" className={cardHeaderClass}>导入本地音色模型（ONNX）</h2>
      <div className="divide-y divide-slate-100">
        <div className={rowClass}>
          <div>
            <label htmlFor="local-onnx-voice-name" className="text-sm font-medium text-slate-900">音色名称</label>
            <p className="mt-0.5 text-xs leading-5 text-slate-500">上传 Colab 导出的 .zip 模型包（含 .onnx 与 tokens.txt）</p>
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
            <p className="mt-0.5 text-xs leading-5 text-slate-500">本地 CPU 离线运行，支持随时重新下载备份</p>
          </div>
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
              {mutation.isPending ? '正在导入…' : '导入音色'}
            </Button>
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
