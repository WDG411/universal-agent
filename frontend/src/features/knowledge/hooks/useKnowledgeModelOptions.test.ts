import { describe, expect, it } from 'vitest';
import type { KnowledgeRetrievalConfig, ModelMetaResponse } from '@/protocol/api';
import { ensureCurrentOption, resolveKnowledgeModelOptions } from './useKnowledgeModelOptions';

const baseConfig: KnowledgeRetrievalConfig = {
  chunk_strategy: 'parent_child_markdown',
  child_chunk_size: 400,
  child_chunk_overlap: 80,
  embedding_model: 'emb-b',
  hybrid_bm25: true,
  rerank_enabled: true,
  rerank_model: 'rerank-b',
  top_k: 6,
};

const sampleCatalog: ModelMetaResponse = {
  loaded_models: ['emb-a', 'emb-b', 'rerank-a', 'rerank-b'],
  roles: { embedding: 'emb-a', rerank: 'rerank-a' },
  model_labels: {
    'emb-a': 'Embedding A',
    'emb-b': 'Embedding B',
    'rerank-a': 'Rerank A',
    'rerank-b': 'Rerank B',
    'emb-legacy': 'Legacy Embedding',
  },
  role_options: [
    {
      role: 'embedding',
      label: '向量模型',
      kind: 'embedding',
      group: 'knowledge',
      default_model: 'emb-a',
      models: ['emb-a', 'emb-b'],
    },
    {
      role: 'rerank',
      label: '重排模型',
      kind: 'rerank',
      group: 'knowledge',
      default_model: 'rerank-a',
      models: ['rerank-a', 'rerank-b'],
    },
  ],
};

describe('ensureCurrentOption', () => {
  it('appends fallback option only when currentValue is missing from options', () => {
    const existing = [{ value: 'a', label: 'Model A' }];
    expect(ensureCurrentOption(existing, 'a', 'Model A')).toBe(existing);
    expect(ensureCurrentOption(existing, undefined)).toBe(existing);
    expect(ensureCurrentOption(existing, 'b', 'Model B')).toEqual([
      { value: 'a', label: 'Model A' },
      { value: 'b', label: 'Model B' },
    ]);
  });
});

describe('resolveKnowledgeModelOptions', () => {
  it('handles undefined catalog and config gracefully', () => {
    const result = resolveKnowledgeModelOptions(undefined, undefined);
    expect(result).toEqual({
      embeddingModels: [],
      rerankModels: [],
      hasEmbeddingModels: false,
      hasRerankModels: false,
      activeEmbeddingOptions: [],
      embeddingOptions: [],
      rerankOptions: [],
      defaultEmbeddingForIngest: '',
      defaultReranker: undefined,
    });
  });

  it('prefers active KB embedding model when still enabled and resolves role default reranker', () => {
    const result = resolveKnowledgeModelOptions(sampleCatalog, baseConfig);
    expect(result.hasEmbeddingModels).toBe(true);
    expect(result.hasRerankModels).toBe(true);
    expect(result.defaultEmbeddingForIngest).toBe('emb-b');
    expect(result.defaultReranker).toBe('rerank-a');
    expect(result.embeddingOptions).toEqual([
      { value: 'emb-a', label: 'Embedding A' },
      { value: 'emb-b', label: 'Embedding B' },
    ]);
  });

  it('falls back to role default for ingest while preserving retired KB models in select options', () => {
    const retiredConfig: KnowledgeRetrievalConfig = {
      ...baseConfig,
      embedding_model: 'emb-legacy',
      rerank_model: 'rerank-removed',
    };
    const result = resolveKnowledgeModelOptions(sampleCatalog, retiredConfig);

    expect(result.defaultEmbeddingForIngest).toBe('emb-a');
    expect(result.activeEmbeddingOptions).toEqual([
      { value: 'emb-a', label: 'Embedding A' },
      { value: 'emb-b', label: 'Embedding B' },
    ]);
    expect(result.embeddingOptions).toEqual([
      { value: 'emb-a', label: 'Embedding A' },
      { value: 'emb-b', label: 'Embedding B' },
      { value: 'emb-legacy', label: 'Legacy Embedding' },
    ]);
    expect(result.rerankOptions).toEqual([
      { value: 'rerank-a', label: 'Rerank A' },
      { value: 'rerank-b', label: 'Rerank B' },
      { value: 'rerank-removed', label: '未命名模型' },
    ]);
  });

  it('falls back to first available model when role default is not in candidate list', () => {
    const catalogWithoutDefault: ModelMetaResponse = {
      ...sampleCatalog,
      role_options: [
        {
          role: 'embedding',
          label: '向量模型',
          kind: 'embedding',
          group: 'knowledge',
          default_model: 'non-existent',
          models: ['emb-b'],
        },
        {
          role: 'rerank',
          label: '重排模型',
          kind: 'rerank',
          group: 'knowledge',
          default_model: '',
          models: ['rerank-b'],
        },
      ],
    };
    const result = resolveKnowledgeModelOptions(catalogWithoutDefault, undefined);
    expect(result.defaultEmbeddingForIngest).toBe('emb-b');
    expect(result.defaultReranker).toBe('rerank-b');
  });
});
