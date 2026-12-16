// 将 Markdown 文本按顶层空行切分为独立渲染块（严格保护围栏代码块内部的空行），
// 供 MarkdownBlock 对历史完成块做 memo 缓存，避免流式输出时全文重复解析与代码高亮。

const REFERENCE_DEF_RE = /^[ ]{0,3}\[[^\]]+\]:[ \t]+\S/m;
const FENCE_OPEN_RE = /^[ ]{0,3}(`{3,}|~{3,})/;

export function splitMarkdownBlocks(markdown: string): string[] {
  if (!markdown) return [];
  if (REFERENCE_DEF_RE.test(markdown)) {
    return [markdown];
  }

  const lines = markdown.split('\n');
  const blocks: string[] = [];
  let current: string[] = [];
  let activeFenceChar: '`' | '~' | null = null;
  let activeFenceLen = 0;

  for (const line of lines) {
    if (activeFenceChar !== null) {
      current.push(line);
      const closeRe = new RegExp(`^[ ]{0,3}${activeFenceChar}{${activeFenceLen},}[ \\t]*$`);
      if (closeRe.test(line)) {
        activeFenceChar = null;
        activeFenceLen = 0;
      }
      continue;
    }

    const fenceMatch = FENCE_OPEN_RE.exec(line);
    if (fenceMatch?.[1]) {
      activeFenceChar = fenceMatch[1][0] as '`' | '~';
      activeFenceLen = fenceMatch[1].length;
      current.push(line);
      continue;
    }

    if (line.trim() === '') {
      if (current.length > 0) {
        blocks.push(current.join('\n'));
        current = [];
      }
      continue;
    }

    current.push(line);
  }

  if (current.length > 0) {
    blocks.push(current.join('\n'));
  }
  return blocks;
}
