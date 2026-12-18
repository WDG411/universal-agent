// 知识库检索配置与召回结果列表的纯函数辅助逻辑。

import type { RetrievedChunkItem } from '@/protocol/api';

export const DEFAULT_KNOWLEDGE_TOP_K = 5;

export function clampKnowledgeTopK(rawValue: string | number): number {
  const numeric = typeof rawValue === 'number' ? rawValue : Number(rawValue);
  const effective = Number.isFinite(numeric) && numeric > 0 ? numeric : DEFAULT_KNOWLEDGE_TOP_K;
  return Math.min(20, Math.max(1, Math.trunc(effective)));
}

export function buildRetrievedChunkKey(
  chunk: Pick<RetrievedChunkItem, 'kb_id' | 'doc_id' | 'parent_id'>,
  index: number,
): string {
  return `${chunk.kb_id}:${chunk.doc_id}:${chunk.parent_id}:${index}`;
}
