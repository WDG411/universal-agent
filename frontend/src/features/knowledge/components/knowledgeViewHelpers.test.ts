import { describe, expect, it } from 'vitest';
import {
  buildRetrievedChunkKey,
  clampKnowledgeTopK,
  DEFAULT_KNOWLEDGE_TOP_K,
} from './knowledgeViewHelpers';

describe('KnowledgeRetrievalSettings / KnowledgeRetrievePanel view helpers', () => {
  it('clampKnowledgeTopK defaults invalid or empty inputs to 5 and clamps into 1..20', () => {
    expect(DEFAULT_KNOWLEDGE_TOP_K).toBe(5);
    expect(clampKnowledgeTopK('')).toBe(5);
    expect(clampKnowledgeTopK('abc')).toBe(5);
    expect(clampKnowledgeTopK('0')).toBe(5);
    expect(clampKnowledgeTopK('-3')).toBe(5);
    expect(clampKnowledgeTopK('1')).toBe(1);
    expect(clampKnowledgeTopK('8')).toBe(8);
    expect(clampKnowledgeTopK('99')).toBe(20);
  });

  it('buildRetrievedChunkKey prevents duplicate React keys when parent_id repeats', () => {
    const chunk = { kb_id: 'kb-1', doc_id: 'doc-1', parent_id: 'p-1' };
    const k0 = buildRetrievedChunkKey(chunk, 0);
    const k1 = buildRetrievedChunkKey(chunk, 1);
    expect(k0).toBe('kb-1:doc-1:p-1:0');
    expect(k1).toBe('kb-1:doc-1:p-1:1');
    expect(k0).not.toBe(k1);
  });
});
