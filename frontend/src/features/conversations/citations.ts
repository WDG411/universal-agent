// 从回答首现顺序生成稳定的引用编号，只纳入当前轮可核验的来源快照。

import type { KnowledgeSource } from '@/protocol/events';  // 复用前后端互通的数据契约。

export interface OrderedCitation {  // 定义 OrderedCitation 所使用的字段或可选类型。
  number: number;  // 提供 number 的值或类型约束。
  cited: boolean;  // 提供 cited 的值或类型约束。
  source: KnowledgeSource;  // 提供 source 的值或类型约束。
  kbName?: string;  // 提供 kbName 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export interface TurnCitations {  // 定义 TurnCitations 所使用的字段或可选类型。
  items: OrderedCitation[];  // 提供 items 的值或类型约束。
  numberById: ReadonlyMap<string, number>;  // 提供 numberById 的值或类型约束。
  citedCount: number;  // 提供 citedCount 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

const SOURCE_HREF_RE = /#source-([a-zA-Z0-9_-]+)/g;  // 计算或保存 SOURCE_HREF_RE。

/**
 * 按正文首次出现顺序为引用编号（[1], [2]...），未在正文中显式标注但参与检索的来源排在后面。
 */
// 按回答中引用首次出现的位置编号。仅保留能关联到本轮工具证据的引用。
export function buildTurnCitations(  // 声明 buildTurnCitations 的调用入口及其输入约定。
  answerText: string,  // 提供 answerText 的值或类型约束。
  sources: ReadonlyMap<string, KnowledgeSource>,  // 提供 sources 的值或类型约束。
  kbNameMap?: ReadonlyMap<string, string>,  // 提供 kbNameMap 的值或类型约束。
): TurnCitations {  // 补全当前数据结构或表达式的这一项。
  if (sources.size === 0) {  // 仅在当前条件满足时执行后续逻辑。
    return { items: [], numberById: new Map(), citedCount: 0 };  // 返回这一分支计算出的对象。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const orderedIds: string[] = [];  // 计算或保存 orderedIds。
  const citedSet = new Set<string>();  // 计算或保存 citedSet。

  for (const match of answerText.matchAll(SOURCE_HREF_RE)) {  // 补全当前数据结构或表达式的这一项。
    const id = match[1];  // 计算或保存 id。
    if (id && sources.has(id) && !citedSet.has(id)) {  // 仅在当前条件满足时执行后续逻辑。
      citedSet.add(id);  // 执行 citedSet.add，更新或消费当前数据。
      orderedIds.push(id);  // 执行 orderedIds.push，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  for (const id of sources.keys()) {  // 补全当前数据结构或表达式的这一项。
    if (!citedSet.has(id)) {  // 仅在当前条件满足时执行后续逻辑。
      orderedIds.push(id);  // 执行 orderedIds.push，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const items: OrderedCitation[] = [];  // 计算或保存 items。
  const numberById = new Map<string, number>();  // 计算或保存 numberById。

  orderedIds.forEach((id, index) => {  // 执行 orderedIds.forEach，更新或消费当前数据。
    const source = sources.get(id);  // 计算或保存 source。
    if (!source) return;  // 仅在当前条件满足时执行后续逻辑。
    const number = index + 1;  // 计算或保存 number。
    numberById.set(id, number);  // 执行 numberById.set，更新或消费当前数据。
    items.push({  // 执行 items.push，更新或消费当前数据。
      number,  // 补全当前数据结构或表达式的这一项。
      cited: citedSet.has(id),  // 提供 cited 的值或类型约束。
      source,  // 补全当前数据结构或表达式的这一项。
      kbName: kbNameMap?.get(source.kb_id),  // 提供 kbName 的值或类型约束。
    });  // 结束或衔接当前声明、表达式或组件参数。
  });  // 结束或衔接当前声明、表达式或组件参数。

  return {  // 返回这一分支计算出的对象。
    items,  // 补全当前数据结构或表达式的这一项。
    numberById,  // 补全当前数据结构或表达式的这一项。
    citedCount: citedSet.size,  // 提供 citedCount 的值或类型约束。
  };  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
