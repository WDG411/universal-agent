// 对比知识库默认配置与可选的模型建议。点击确认才提交后台向量化。

import { useState, type FormEvent } from 'react';
import { Sparkles } from 'lucide-react';
import { toast } from 'sonner';
import type { ChunkingConfig, KnowledgeDocumentItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';
import { useIngestKnowledgeDocument, useRecommendDocumentChunking } from '../api';

function ChunkingSummary({ config }: { config: ChunkingConfig }) {
  const label = config.chunk_strategy === 'parent_child_markdown' ? '按章节做父子分块' : '固定窗口递归切分';
  return (
    <span className="mt-1 block text-xs leading-relaxed text-zinc-600">
      {label} · 子块 {config.child_chunk_size} 字符 · 重叠 {config.child_chunk_overlap} 字符
    </span>
  );
}

interface DocumentIngestDialogProps {
  document: KnowledgeDocumentItem;
  defaults: ChunkingConfig;
  embeddingModel: string;
  onClose: () => void;
}

export function DocumentIngestDialog({ document, defaults, embeddingModel, onClose }: DocumentIngestDialogProps) {
  const advisor = useRecommendDocumentChunking();
  const ingest = useIngestKnowledgeDocument();
  const [useRecommendation, setUseRecommendation] = useState(false);
  const suggestion = advisor.data;
  // 仅待入库文档允许提交。判断服务端状态可以兼容另一个页面先确认的情况。
  const canSubmit = !ingest.isPending && document.status === 'uploaded';

  // 选中建议时才传分块覆盖值，其余情况由服务端读取库默认配置。
  function confirmIngestion(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!canSubmit || (useRecommendation && !suggestion)) return;
    ingest.mutate(
      { doc_id: document.doc_id, chunking: useRecommendation ? suggestion?.chunking : undefined },
      {
        onSuccess: () => {
          toast.success(`「${document.name}」已提交入库`);
          onClose();
        },
      },
    );
  }

  return (
    <DialogRoot open onOpenChange={(open) => { if (!open) onClose(); }}>
      <DialogContent title="确认文档入库" description={document.name} className="max-h-[90dvh] w-[calc(100%-2rem)] overflow-auto break-words">
        <form onSubmit={confirmIngestion} className="space-y-4">
          <fieldset disabled={!canSubmit} className="space-y-2">
            <legend className="mb-2 text-xs font-medium text-zinc-700">分块策略</legend>
            <label className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-zinc-200 p-3 text-sm">
              <input
                className="mt-0.5 accent-indigo-600"
                type="radio"
                name="chunking"
                checked={!useRecommendation}
                onChange={() => setUseRecommendation(false)}
              />
              <span>
                <span className="font-medium">使用知识库默认</span>
                <ChunkingSummary config={defaults} />
              </span>
            </label>
            {suggestion ? (
              <label className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-zinc-200 p-3 text-sm">
                <input
                  className="mt-0.5 accent-indigo-600"
                  type="radio"
                  name="chunking"
                  checked={useRecommendation}
                  onChange={() => setUseRecommendation(true)}
                />
                <span>
                  <span className="font-medium">使用模型建议</span>
                  <ChunkingSummary config={suggestion.chunking} />
                  <span className="mt-2 block text-xs leading-relaxed text-zinc-600">{suggestion.reason}</span>
                </span>
              </label>
            ) : (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={advisor.isPending || !canSubmit}
                onClick={() => advisor.mutate({ doc_id: document.doc_id })}
              >
                <Sparkles className="h-3.5 w-3.5" />
                {advisor.isPending ? '正在生成建议…' : advisor.isError ? '重新生成建议' : '生成分块建议'}
              </Button>
            )}
            {advisor.isError && (
              <p role="status" className="text-xs leading-relaxed text-zinc-600">
                {advisor.error instanceof ApiError ? advisor.error.message : '生成建议失败，可以继续使用默认配置。'}
              </p>
            )}
          </fieldset>
          <p className="text-xs text-zinc-500">向量模型 · {embeddingModel}</p>
          {ingest.isError && (
            <p role="alert" className="text-xs leading-relaxed text-red-600">
              {ingest.error instanceof ApiError ? ingest.error.message : '提交入库失败，请重试。'}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <Button type="button" size="sm" variant="outline" onClick={onClose}>稍后入库</Button>
            <Button type="submit" size="sm" disabled={!canSubmit}>
              {ingest.isPending ? '正在提交…' : canSubmit ? '开始入库' : '已提交入库'}
            </Button>
          </div>
        </form>
      </DialogContent>
    </DialogRoot>
  );
}
