import { describe, expect, it } from 'vitest';
import { splitMarkdownBlocks } from './markdownBlocks';

describe('splitMarkdownBlocks', () => {
  it('splits paragraphs on blank lines while preserving fenced code blocks with internal blank lines', () => {
    const md = [
      '# 标题',
      '',
      '第一段说明。',
      '',
      '```ts',
      'function a() {',
      '',
      '  return 1;',
      '}',
      '```',
      '',
      '尾部流式段落',
    ].join('\n');

    expect(splitMarkdownBlocks(md)).toEqual([
      '# 标题',
      '第一段说明。',
      '```ts\nfunction a() {\n\n  return 1;\n}\n```',
      '尾部流式段落',
    ]);
  });

  it('keeps an unclosed streaming code fence intact as a single trailing block', () => {
    const md = '前文。\n\n```python\ndef foo():\n\n    return 42';
    expect(splitMarkdownBlocks(md)).toEqual([
      '前文。',
      '```python\ndef foo():\n\n    return 42',
    ]);
  });

  it('falls back to a single block when reference-style link definitions are present', () => {
    const md = '查看 [文档][ref]。\n\n[ref]: https://example.com';
    expect(splitMarkdownBlocks(md)).toEqual([md]);
  });
});
