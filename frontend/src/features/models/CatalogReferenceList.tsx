import type { CatalogReferences } from '@/protocol/api';

const jobStatus: Record<string, string> = {
  queued: '排队中',
  parsing: '解析中',
  indexing: '正在建索引',
  succeeded: '已完成',
  failed: '失败',
};

export function CatalogReferenceList({ references }: { references: CatalogReferences }) {
  const sections = [
    { label: '默认职责', entries: references.roles.map((name) => ({ name, note: '' })) },
    {
      label: '知识库',
      entries: references.knowledge_bases.map((name) => ({ name, note: '' })),
      other: references.other_knowledge_bases ? `其他账号的知识库 ${references.other_knowledge_bases} 个` : '',
    },
    {
      label: '入库记录',
      entries: references.ingestion_jobs.map(({ file_name, knowledge_base, status }) => ({
        name: file_name, note: `${knowledge_base} · ${jobStatus[status] ?? status}`,
      })),
      other: references.other_ingestion_jobs ? `其他账号的入库记录 ${references.other_ingestion_jobs} 条` : '',
    },
  ];

  return (
    <div className="mb-4 space-y-2">
      <p role="alert" className="text-sm font-medium text-slate-800">请先处理以下模型引用</p>
      <div className="max-h-52 divide-y divide-slate-200 overflow-y-auto overscroll-contain rounded-lg border border-slate-200 bg-slate-50/60" tabIndex={0} role="region" aria-label="阻止删除的引用">
        {sections.filter(({ entries, other }) => entries.length || other).map(({ label, entries, other }) => (
          <section key={label} className="px-3 py-2">
            <h3 className="mb-1 text-xs font-semibold text-slate-600">{label}</h3>
            <ul aria-label={label} className="space-y-1 text-sm text-slate-900">
              {entries.map(({ name, note }, index) => (
                <li key={index} className="break-all">
                  {name}
                  {note && <div className="text-xs text-slate-500">{note}</div>}
                </li>
              ))}
              {other && <li className="text-xs text-slate-500">{other}</li>}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
