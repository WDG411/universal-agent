import { describe, expect, it } from 'vitest';
import type { KnowledgeBaseItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';
import { createQueuedConfigRunner } from './useQueuedKnowledgeConfig';

const sampleKb: KnowledgeBaseItem = {
  kb_id: 'kb-1',
  name: '产品手册',
  description: '',
  updated_at: '2026-12-18T00:00:00Z',
  documents: [],
  config: {
    chunk_strategy: 'parent_child_markdown',
    child_chunk_size: 500,
    child_chunk_overlap: 80,
    embedding_model: 'emb-1',
    hybrid_bm25: true,
    rerank_enabled: false,
    rerank_model: '',
    top_k: 5,
    query_strategy: 'single',
  },
};

const flushMicrotasks = async (turns = 6) => {
  for (let i = 0; i < turns; i += 1) {
    await Promise.resolve();
  }
};

describe('createQueuedConfigRunner', () => {
  it('merges rapid consecutive patches in strict serial order without overwriting prior switches', async () => {
    const sent: KnowledgeBaseItem['config'][] = [];
    const resolvers: Array<() => void> = [];
    const errors: string[] = [];

    const runner = createQueuedConfigRunner(
      async ({ config }) => {
        sent.push(config);
        await new Promise<void>((resolve) => {
          resolvers.push(resolve);
        });
        return { ...sampleKb, config };
      },
      (msg) => errors.push(msg),
    );

    const p1 = runner.enqueue(sampleKb, { hybrid_bm25: false });
    const p2 = runner.enqueue(sampleKb, { top_k: 9, query_strategy: 'multi_query' });

    await flushMicrotasks();
    expect(sent).toHaveLength(1);
    expect(sent[0].hybrid_bm25).toBe(false);
    expect(sent[0].top_k).toBe(5);

    resolvers[0]();
    await p1;
    await flushMicrotasks();

    expect(sent).toHaveLength(2);
    expect(sent[1].hybrid_bm25).toBe(false);
    expect(sent[1].top_k).toBe(9);
    expect(sent[1].query_strategy).toBe('multi_query');

    resolvers[1]();
    await p2;

    expect(errors).toEqual([]);
    expect(runner.getDraft('kb-1')).toBeUndefined();
  });

  it('clears failed draft and surfaces error message while allowing subsequent patches', async () => {
    const errors: string[] = [];
    let attempt = 0;

    const runner = createQueuedConfigRunner(
      async ({ config }) => {
        attempt += 1;
        if (attempt === 1) {
          throw new ApiError('后端校验失败', 400, 'INVALID_CHUNKING_CONFIG');
        }
        return { ...sampleKb, config };
      },
      (msg) => errors.push(msg),
    );

    await runner.enqueue(sampleKb, { top_k: 12 });
    expect(errors).toEqual(['后端校验失败']);
    expect(runner.getDraft('kb-1')).toBeUndefined();

    await runner.enqueue(sampleKb, { top_k: 7 });
    expect(attempt).toBe(2);
    expect(errors).toEqual(['后端校验失败']);
  });
});
