// 从回答首现顺序生成稳定的引用编号，只纳入当前轮可核验的来源快照。

import type { KnowledgeSource } from '@/protocol/events';

export interface OrderedCitation {
  number: number;
  cited: boolean;
  source: KnowledgeSource;
  kbName?: string;
}

export interface TurnCitations {
  items: OrderedCitation[];
  numberById: ReadonlyMap<string, number>;
  citedCount: number;
}

const SOURCE_HREF_RE = /#source-([a-zA-Z0-9_-]+)/g;

/**
 * 按正文首次出现顺序为引用编号（[1], [2]...），未在正文中显式标注但参与检索的来源排在后面。
 */
// 按回答中引用首次出现的位置编号。仅保留能关联到本轮工具证据的引用。
export function buildTurnCitations(
  answerText: string,
  sources: ReadonlyMap<string, KnowledgeSource>,
  kbNameMap?: ReadonlyMap<string, string>,
): TurnCitations {
  if (sources.size === 0) {
    return { items: [], numberById: new Map(), citedCount: 0 };
  }

  const orderedIds: string[] = [];
  const citedSet = new Set<string>();

  for (const match of answerText.matchAll(SOURCE_HREF_RE)) {
    const id = match[1];
    if (id && sources.has(id) && !citedSet.has(id)) {
      citedSet.add(id);
      orderedIds.push(id);
    }
  }

  for (const id of sources.keys()) {
    if (!citedSet.has(id)) {
      orderedIds.push(id);
    }
  }

  const items: OrderedCitation[] = [];
  const numberById = new Map<string, number>();

  orderedIds.forEach((id, index) => {
    const source = sources.get(id);
    if (!source) return;
    const number = index + 1;
    numberById.set(id, number);
    items.push({
      number,
      cited: citedSet.has(id),
      source,
      kbName: kbNameMap?.get(source.kb_id),
    });
  });

  return {
    items,
    numberById,
    citedCount: citedSet.size,
  };
}
