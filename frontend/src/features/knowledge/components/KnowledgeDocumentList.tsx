// 展示文件、索引状态、PDF 进度与对应操作，使用统一暖色调表面层级与表格边框契约。

import { useState } from 'react';
import { FileText, Search, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import type { KnowledgeDocumentItem } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { Switch } from '@/shared/components/ui/Switch';
import { formatBytes, formatDateTime } from '@/shared/lib/format';
import { useRetryKnowledgeDocument, useToggleKnowledgeDocument } from '../api';

function statusBadge({ status, enabled, ingest_stage }: KnowledgeDocumentItem) {
  if (status === 'uploaded') {
    return { tone: 'neutral' as const, label: '待入库' };
  }
  if (status === 'failed') {
    return { tone: 'red' as const, label: '入库失败' };
  }
  if (status === 'processing') {
    const label = ingest_stage === 'queued' ? '排队中' : ingest_stage === 'parsing' ? '解析中' : '索引中';
    return { tone: 'blue' as const, label };
  }
  return enabled
    ? { tone: 'green' as const, label: '已就绪' }
    : { tone: 'neutral' as const, label: '已停用' };
}

interface KnowledgeDocumentListProps {
  documents: KnowledgeDocumentItem[];
  updatedAt: string;
  ingestDisabled: boolean;
  deleting: boolean;
  onIngest: (docId: string) => void;
  onDelete: (document: KnowledgeDocumentItem) => void;
}

export function KnowledgeDocumentList({
  documents, updatedAt, ingestDisabled, deleting, onIngest, onDelete,
}: KnowledgeDocumentListProps) {
  const [searchQuery, setSearchQuery] = useState('');
  const retryDocMutation = useRetryKnowledgeDocument();
  const toggleDocMutation = useToggleKnowledgeDocument();
  const query = searchQuery.trim().toLowerCase();
  const filteredDocuments = documents.filter((doc) => doc.name.toLowerCase().includes(query));

  return (
    <div className="overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest shadow-subtle dark:bg-surface-container-low">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-outline-variant px-4 py-2.5">
        <div className="relative w-full sm:w-64">
          <Search className="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-on-surface-variant" />
          <input
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder="筛选文档名称..."
            className="h-8 w-full rounded-full border border-outline-variant bg-surface-container-low pr-3 pl-8.5 text-xs text-on-surface placeholder:text-on-surface-variant/65 focus:border-primary focus:bg-surface-container-lowest focus:outline-none focus:ring-2 focus:ring-primary/20 dark:bg-surface-container"
          />
        </div>
        <span className="font-mono text-[11px] tabular-nums text-on-surface-variant">
          最近更新：{formatDateTime(updatedAt)}
        </span>
      </div>

      {filteredDocuments.length === 0 ? (
        <div className="py-10 text-center text-xs text-on-surface-variant">暂无匹配文档</div>
      ) : (
        <div className="divide-y divide-outline-variant/70">
          {filteredDocuments.map((doc) => {
            const badge = statusBadge(doc);
            return (
              <div
                key={doc.doc_id}
                className="flex items-center justify-between gap-4 px-4 py-3 text-xs transition-colors hover:bg-surface-container-low/80 dark:hover:bg-surface-container/60"
              >
                <div className="flex min-w-0 items-center gap-3">
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-outline-variant bg-surface-container-low text-on-surface-variant dark:bg-surface-container">
                    <FileText className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <div className="truncate font-medium text-on-surface">{doc.name}</div>
                    <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-on-surface-variant">
                      <span>{doc.file_type}</span>
                      <span>·</span>
                      <span className="font-mono tabular-nums">{formatBytes(doc.size_bytes)}</span>
                      {doc.status !== 'uploaded' && (
                        <>
                          <span>·</span>
                          <span className="tabular-nums">{doc.parent_chunks} 父块 / {doc.child_chunks} 子块</span>
                        </>
                      )}
                      <span>·</span>
                      <span className="tabular-nums">{formatDateTime(doc.uploaded_at)}</span>
                    </div>
                    {doc.pages_done != null && doc.pages_total != null && (
                      <div className="mt-1 font-mono text-[11px] tabular-nums text-on-surface-variant">
                        已解析 {doc.pages_done} / {doc.pages_total} 页
                      </div>
                    )}
                    {doc.error_message && (
                      <div className="mt-1 text-[11px] text-error">
                        {doc.error_message}
                      </div>
                    )}
                  </div>
                </div>

                <div className="flex shrink-0 items-center gap-3">
                  <Badge tone={badge.tone}>{badge.label}</Badge>
                  {doc.status === 'uploaded' && (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={ingestDisabled}
                      onClick={() => onIngest(doc.doc_id)}
                    >
                      配置并入库
                    </Button>
                  )}
                  {doc.status === 'failed' && (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={retryDocMutation.isPending}
                      onClick={() => retryDocMutation.mutate(
                        { doc_id: doc.doc_id },
                        {
                          onError: (err) => toast.error(getErrorMessage(err, '重新入队失败')),
                        },
                      )}
                    >
                      重试入库
                    </Button>
                  )}
                  {doc.status === 'ready' && (
                    <Switch
                      checked={doc.enabled}
                      disabled={toggleDocMutation.isPending}
                      onCheckedChange={(checked) =>
                        toggleDocMutation.mutate(
                          { doc_id: doc.doc_id, enabled: checked },
                          {
                            onError: (err) => toast.error(getErrorMessage(err, '切换文档状态失败')),
                          },
                        )
                      }
                    />
                  )}
                  <button
                    type="button"
                    title="移除文档"
                    disabled={doc.status === 'processing' || deleting}
                    onClick={() => onDelete(doc)}
                    className="cursor-pointer rounded-lg p-1.5 text-on-surface-variant transition-colors hover:bg-error-container hover:text-error disabled:cursor-not-allowed disabled:opacity-40"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
