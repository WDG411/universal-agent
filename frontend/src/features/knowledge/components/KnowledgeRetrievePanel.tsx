// 知识库检索预览测试面板：输入查询词，按当前知识库分块与重排策略实时展示召回父块。

import { useState } from 'react';
import { Loader2, Search } from 'lucide-react';
import { toast } from 'sonner';
import { getErrorMessage } from '@/shared/api/error';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { useRetrievePreview } from '../api';
import { buildRetrievedChunkKey } from './knowledgeViewHelpers';

interface KnowledgeRetrievePanelProps {
  kbId: string;
  topK: number;
}

export function KnowledgeRetrievePanel({ kbId, topK }: KnowledgeRetrievePanelProps) {
  const [query, setQuery] = useState('');
  const retrievePreviewMutation = useRetrievePreview();

  async function handleRetrieveTest() {
    const trimmed = query.trim();
    if (!trimmed) return;
    try {
      await retrievePreviewMutation.mutateAsync({
        query: trimmed,
        kb_ids: [kbId],
        top_k: topK,
      });
    } catch (err) {
      toast.error(getErrorMessage(err, '召回测试失败'));
    }
  }

  return (
    <div className="space-y-4">
      <div className="rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 shadow-subtle sm:p-5 dark:bg-surface-container-low">
        <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (e.key === 'Enter') {
                void handleRetrieveTest();
              }
            }}
            placeholder="输入问题，按当前知识库策略检索"
            className="h-10 w-full sm:h-9 sm:flex-1"
          />
          <Button
            size="sm"
            disabled={!query.trim() || retrievePreviewMutation.isPending}
            onClick={() => void handleRetrieveTest()}
            className="h-10 w-full shrink-0 px-4 sm:h-9 sm:w-auto"
          >
            {retrievePreviewMutation.isPending ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Search className="h-3.5 w-3.5" />
            )}
            <span>执行检索</span>
          </Button>
        </div>
      </div>

      {retrievePreviewMutation.data && (
        <div className="space-y-3">
          {retrievePreviewMutation.data.length === 0 ? (
            <div className="rounded-2xl border border-outline-variant bg-surface-container-lowest py-10 text-center text-xs text-on-surface-variant dark:bg-surface-container-low">
              未在当前启用的文档中检索到匹配父块
            </div>
          ) : (
            retrievePreviewMutation.data.map((chunk, idx) => (
              <div
                key={buildRetrievedChunkKey(chunk, idx)}
                className="rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 shadow-subtle dark:bg-surface-container-low"
              >
                <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-2 text-xs">
                    <Badge tone="blue">#{idx + 1}</Badge>
                    <span className="font-semibold text-on-surface">{chunk.file_name}</span>
                    {(chunk.section_path ?? []).length > 0 && (
                      <span className="text-[11px] text-on-surface-variant">
                        {(chunk.section_path ?? []).join(' › ')}
                      </span>
                    )}
                  </div>
                  <span className="rounded-full border border-success/25 bg-success/12 px-2.5 py-0.5 font-mono text-[11px] font-medium tabular-nums text-success">
                    score: {chunk.score.toFixed(4)}
                  </span>
                </div>
                <p className="text-xs leading-relaxed whitespace-pre-wrap text-on-surface-variant">
                  {chunk.content}
                </p>
              </div>
            ))
          )}
        </div>
      )}
    </div>
  );
}
