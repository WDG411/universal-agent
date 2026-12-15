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
    },
    {
      label: '入库记录',
      entries: references.ingestion_jobs.map(({ file_name, knowledge_base, status }) => ({
        name: file_name, note: `${knowledge_base} · ${jobStatus[status] ?? status}`,
      })),
    },
  ];

  return (
    <div className="mb-4 space-y-2">
      <p role="alert" className="text-sm font-medium text-warning">继续删除将解除或影响以下引用</p>
      <div className="max-h-52 divide-y divide-outline-variant/60 overflow-y-auto overscroll-contain rounded-xl border border-warning/30 bg-warning/8" tabIndex={0} role="region" aria-label="受影响的模型引用">
        {sections.filter(({ entries }) => entries.length).map(({ label, entries }) => (
          <section key={label} className="px-3 py-2">
            <h3 className="mb-1 text-xs font-semibold text-on-surface-variant">{label}</h3>
            <ul aria-label={label} className="space-y-1 text-sm text-on-surface">
              {entries.map(({ name, note }, index) => (
                <li key={index} className="break-all">
                  {name}
                  {note && <div className="text-xs text-on-surface-variant">{note}</div>}
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
