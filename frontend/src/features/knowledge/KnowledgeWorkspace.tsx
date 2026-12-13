import { useMemo, useState, type FormEvent } from 'react';
import { Link } from 'react-router-dom';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { ColumnDef } from '@tanstack/react-table';
import {
  ArrowLeft,
  BookOpen,
  FileSearch,
  FileText,
  Search,
  Trash2,
} from 'lucide-react';
import { toast } from 'sonner';
import type {
  DocumentStatus,
  HybridSearchHit,
  KnowledgeDocument,
} from '@/protocol/knowledge';
import { DataTable } from '@/shared/components/DataTable';
import { PillBadge, type PillBadgeTone } from '@/shared/components/PillBadge';
import {
  deleteKnowledgeDocument,
  fetchKnowledgeBases,
  fetchKnowledgeDocuments,
  runHybridSearch,
} from './knowledgeApi';

const STATUS_META: Record<DocumentStatus, { label: string; tone: PillBadgeTone }> = {
  ready: { label: '已就绪', tone: 'success' },
  indexing: { label: '索引中', tone: 'warning' },
  failed: { label: '解析失败', tone: 'danger' },
};

function formatBytes(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / (1024 * 1024)).toFixed(2)} MB`;
}

export function KnowledgeWorkspace() {
  const queryClient = useQueryClient();
  const [selectedKbId, setSelectedKbId] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState('');
  const [selectedHit, setSelectedHit] = useState<HybridSearchHit | null>(null);

  const { data: bases = [], isLoading: loadingBases } = useQuery({
    queryKey: ['knowledge-bases'],
    queryFn: fetchKnowledgeBases,
  });

  const activeKbId = selectedKbId ?? bases[0]?.id ?? null;

  const { data: documents = [], isLoading: loadingDocs } = useQuery({
    queryKey: ['knowledge-documents', activeKbId],
    queryFn: () => fetchKnowledgeDocuments(activeKbId!),
    enabled: Boolean(activeKbId),
  });

  const deleteMutation = useMutation({
    mutationFn: ({ kbId, docId }: { kbId: string; docId: string }) =>
      deleteKnowledgeDocument(kbId, docId),
    onSuccess: () => {
      toast.success('文档已删除');
      void queryClient.invalidateQueries({ queryKey: ['knowledge-documents', activeKbId] });
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '删除文档失败');
    },
  });

  const searchMutation = useMutation({
    mutationFn: (query: string) =>
      runHybridSearch({
        kb_id: activeKbId!,
        query,
        top_k: 8,
        alpha: 0.65,
      }),
    onSuccess: (res) => {
      setSelectedHit(res.hits[0] ?? null);
    },
    onError: (err) => {
      toast.error(err instanceof Error ? err.message : '混合检索失败');
    },
  });

  const columns = useMemo<ColumnDef<KnowledgeDocument, unknown>[]>(
    () => [
      {
        accessorKey: 'title',
        header: '文档名称',
        cell: ({ row }) => (
          <div className="flex items-center gap-2">
            <FileText className="h-4 w-4 shrink-0 text-slate-400" />
            <div className="min-w-0">
              <div className="truncate font-medium text-slate-900">{row.original.title}</div>
              <div className="truncate text-xs text-slate-400">{row.original.file_name}</div>
            </div>
          </div>
        ),
      },
      {
        accessorKey: 'page_count',
        header: '页数',
        cell: ({ row }) => <span>{row.original.page_count} 页</span>,
      },
      {
        accessorKey: 'chunk_count',
        header: '分块数',
      },
      {
        accessorKey: 'size_bytes',
        header: '大小',
        cell: ({ row }) => <span>{formatBytes(row.original.size_bytes)}</span>,
      },
      {
        accessorKey: 'status',
        header: '状态',
        cell: ({ row }) => {
          const meta = STATUS_META[row.original.status];
          return <PillBadge tone={meta.tone}>{meta.label}</PillBadge>;
        },
      },
      {
        id: 'actions',
        header: '操作',
        enableSorting: false,
        cell: ({ row }) => (
          <button
            type="button"
            onClick={() => {
              if (!activeKbId) return;
              deleteMutation.mutate({ kbId: activeKbId, docId: row.original.id });
            }}
            className="inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs font-medium text-rose-600 hover:bg-rose-50"
          >
            <Trash2 className="h-3.5 w-3.5" />
            删除
          </button>
        ),
      },
    ],
    [activeKbId, deleteMutation],
  );

  function handleSearchSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = searchQuery.trim();
    if (!trimmed || !activeKbId) {
      return;
    }
    searchMutation.mutate(trimmed);
  }

  return (
    <div className="min-h-screen bg-slate-50">
      <header className="border-b border-slate-200 bg-white px-6 py-3.5">
        <div className="mx-auto flex max-w-7xl items-center justify-between">
          <div className="flex items-center gap-3">
            <Link
              to="/"
              className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
            >
              <ArrowLeft className="h-3.5 w-3.5" />
              返回对话
            </Link>
            <div className="flex items-center gap-2">
              <BookOpen className="h-4 w-4 text-slate-700" />
              <h1 className="text-base font-semibold text-slate-900">知识库工作区</h1>
            </div>
          </div>

          <div className="flex items-center gap-2">
            {bases.map((kb) => (
              <button
                key={kb.id}
                type="button"
                onClick={() => {
                  setSelectedKbId(kb.id);
                  setSelectedHit(null);
                }}
                className={`rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                  kb.id === activeKbId
                    ? 'bg-slate-900 text-white'
                    : 'border border-slate-200 bg-white text-slate-600 hover:bg-slate-100'
                }`}
              >
                {kb.name} ({kb.doc_count})
              </button>
            ))}
          </div>
        </div>
      </header>

      <main className="mx-auto grid max-w-7xl grid-cols-1 gap-6 px-6 py-6 lg:grid-cols-12">
        <section className="space-y-4 lg:col-span-7">
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-semibold text-slate-900">文档列表</h2>
            {loadingBases ? (
              <span className="text-xs text-slate-400">正在加载知识库</span>
            ) : null}
          </div>

          <DataTable
            data={documents}
            columns={columns}
            isLoading={loadingDocs}
            searchPlaceholder="按文档名称筛选"
            emptyText="当前知识库暂无文档"
          />
        </section>

        <section className="space-y-4 lg:col-span-5">
          <div className="flex items-center gap-2">
            <FileSearch className="h-4 w-4 text-slate-700" />
            <h2 className="text-sm font-semibold text-slate-900">混合检索与页码定位</h2>
          </div>

          <form onSubmit={handleSearchSubmit} className="flex gap-2">
            <div className="relative flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-400" />
              <input
                type="text"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="输入检索词验证向量 + 关键词召回"
                className="w-full rounded-lg border border-slate-200 bg-white py-2 pl-9 pr-3 text-sm text-slate-900 placeholder:text-slate-400 focus:border-slate-500 focus:outline-none"
              />
            </div>
            <button
              type="submit"
              disabled={!activeKbId || !searchQuery.trim() || searchMutation.isPending}
              className="rounded-lg bg-slate-900 px-4 py-2 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
            >
              {searchMutation.isPending ? '检索中' : '检索'}
            </button>
          </form>

          {searchMutation.data ? (
            <div className="space-y-3">
              <div className="flex items-center justify-between text-xs text-slate-500">
                <span>命中 {searchMutation.data.hits.length} 条片段</span>
                <span>耗时 {searchMutation.data.elapsed_ms} ms</span>
              </div>

              <div className="space-y-2">
                {searchMutation.data.hits.map((hit) => {
                  const active = selectedHit?.chunk_id === hit.chunk_id;
                  return (
                    <button
                      key={hit.chunk_id}
                      type="button"
                      onClick={() => setSelectedHit(hit)}
                      className={`w-full rounded-xl border p-3 text-left transition-colors ${
                        active
                          ? 'border-sky-400 bg-sky-50/50'
                          : 'border-slate-200 bg-white hover:border-slate-300'
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="truncate text-xs font-semibold text-slate-900">
                          {hit.doc_title}
                        </span>
                        <div className="flex shrink-0 items-center gap-1.5">
                          <PillBadge tone="warning">第 {hit.page_number} 页</PillBadge>
                          <PillBadge>融合 {(hit.fused_score * 100).toFixed(1)}%</PillBadge>
                        </div>
                      </div>
                      <p className="mt-1.5 line-clamp-2 text-xs leading-relaxed text-slate-600">
                        {hit.content}
                      </p>
                    </button>
                  );
                })}
              </div>

              {selectedHit ? (
                <div className="rounded-xl border border-amber-200 bg-amber-50/70 p-4 text-xs">
                  <div className="flex items-center justify-between">
                    <span className="font-semibold text-slate-900">
                      页码定位预览 · {selectedHit.doc_title}
                    </span>
                    <PillBadge tone="warning">第 {selectedHit.page_number} 页</PillBadge>
                  </div>
                  <p className="mt-2 whitespace-pre-wrap leading-relaxed text-slate-800">
                    {selectedHit.content}
                  </p>
                  <div className="mt-2.5 flex gap-3 text-[11px] text-slate-500">
                    <span>向量分 {(selectedHit.dense_score * 100).toFixed(1)}%</span>
                    <span>词法分 {(selectedHit.sparse_score * 100).toFixed(1)}%</span>
                  </div>
                </div>
              ) : null}
            </div>
          ) : (
            <div className="rounded-xl border border-dashed border-slate-200 bg-white p-8 text-center text-xs text-slate-400">
              输入关键词以预览混合检索召回片段与页码高亮
            </div>
          )}
        </section>
      </main>
    </div>
  );
}

export default KnowledgeWorkspace;
