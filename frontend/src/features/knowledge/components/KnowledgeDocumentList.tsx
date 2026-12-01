// 展示文件、索引状态、PDF 进度与对应操作，文档身份使用后端 UUID。

import { useState } from 'react';
import { FileText, Search, Trash2 } from 'lucide-react';
import { toast } from 'sonner';
import type { KnowledgeDocumentItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { Switch } from '@/shared/components/ui/Switch';
import { useRetryKnowledgeDocument, useToggleKnowledgeDocument } from '../api';

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function formatDateTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return date.toLocaleString('zh-CN', { hour12: false });
}

// 主状态负责区分待入库、失败和就绪；处理中的细分阶段由 ingest_stage 提供。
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
    <div className="overflow-hidden rounded-2xl border border-zinc-200/80 bg-white shadow-2xs">
      <div className="flex items-center justify-between border-b border-zinc-100 px-4 py-2.5">
        <div className="relative w-64">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-zinc-400" />
          <input
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder="筛选文档名称..."
            className="h-7 w-full rounded-lg bg-zinc-50 pr-2.5 pl-8 text-xs text-zinc-800 placeholder:text-zinc-400 focus:bg-zinc-100/80 focus:outline-none"
          />
        </div>
        <span className="text-[11px] text-zinc-400">
          最近更新：{formatDateTime(updatedAt)}
        </span>
      </div>

      {filteredDocuments.length === 0 ? (
        <div className="py-10 text-center text-xs text-zinc-400">暂无匹配文档</div>
      ) : (
        <div className="divide-y divide-zinc-100">
          {filteredDocuments.map((doc) => {
            const badge = statusBadge(doc);
            return (
              <div
                key={doc.doc_id}
                className="flex items-center justify-between gap-4 px-4 py-3 text-xs transition-colors hover:bg-zinc-50/60"
              >
                <div className="flex min-w-0 items-center gap-3">
                  <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-zinc-200/80 bg-zinc-50 text-zinc-600">
                    <FileText className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <div className="truncate font-medium text-zinc-900">{doc.name}</div>
                    <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11px] text-zinc-400">
                      <span>{doc.file_type}</span>
                      <span>·</span>
                      <span>{formatBytes(doc.size_bytes)}</span>
                      {doc.status !== 'uploaded' && (
                        <>
                          <span>·</span>
                          <span>{doc.parent_chunks} 父块 / {doc.child_chunks} 子块</span>
                        </>
                      )}
                      <span>·</span>
                      <span>{formatDateTime(doc.uploaded_at)}</span>
                    </div>
                    {doc.pages_done != null && doc.pages_total != null && (
                      <div className="mt-1 text-[11px] text-zinc-500">
                        已解析 {doc.pages_done} / {doc.pages_total} 页
                      </div>
                    )}
                    {doc.error_message && (
                      <div className="mt-1 text-[11px] text-red-600">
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
                          onError: (err) => toast.error(err instanceof ApiError ? err.message : '重新入队失败'),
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
                            onError: (err) => toast.error(
                              err instanceof ApiError ? err.message : '切换文档状态失败',
                            ),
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
                    className="rounded-lg p-1.5 text-zinc-400 transition-colors hover:bg-red-50 hover:text-red-600 cursor-pointer"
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
