import { useState } from 'react';
import { Button } from '@/shared/components/ui/Button';
import type { useClearLocalVoiceProfiles } from './api';

interface ModelReference {
  id: string;
  label: string;
}

interface VoiceReferenceRecoveryProps {
  models: ModelReference[];
  cleanup: ReturnType<typeof useClearLocalVoiceProfiles>;
}

export function VoiceReferenceRecovery({ models, cleanup }: VoiceReferenceRecoveryProps) {
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [cleared, setCleared] = useState<string[]>([]);
  const [notice, setNotice] = useState('');
  const remaining = models.filter((model) => !cleared.includes(model.id));
  const selected = remaining.find((model) => model.id === selectedId);

  return (
    <div className="mb-3 space-y-2 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm text-amber-950">
      {notice && <p role="status">{notice}</p>}
      {!selected && remaining.map((model) => (
        <Button key={model.id} type="button" variant="outline" size="sm" onClick={() => {
          cleanup.reset();
          setSelectedId(model.id);
        }}>
          清理 {model.label} 的本地音色
        </Button>
      ))}
      {selected && (
        <>
          <p>将移除所有用户在「{selected.label}」上的本地音色记录。百炼里的音色需另行删除。</p>
          {cleanup.error && <p role="alert" className="text-red-700">{cleanup.error.message}</p>}
          <div className="flex flex-wrap gap-2">
            <Button type="button" variant="outline" size="sm" disabled={cleanup.isPending} onClick={() => setSelectedId(null)}>
              返回
            </Button>
            <Button type="button" size="sm" className="bg-red-600 text-white hover:bg-red-700" disabled={cleanup.isPending}
              onClick={() => cleanup.mutate(selected.id, {
                onSuccess: ({ removed_voice_profiles }) => {
                  setCleared((ids) => [...ids, selected.id]);
                  setSelectedId(null);
                  setNotice('已清理「' + selected.label + '」的 ' + removed_voice_profiles + ' 条本地音色记录。');
                },
              })}
            >
              {cleanup.isPending ? '正在清理…' : '确认清理本地音色'}
            </Button>
          </div>
        </>
      )}
      {!remaining.length && <p>可以重试刚才的操作。</p>}
    </div>
  );
}
