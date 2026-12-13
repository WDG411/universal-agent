// 知识库模型角色选项解析与回退逻辑（纯函数 + React memo Hook）：
// 从模型目录元数据中提取向量与重排候选列表、默认入库模型、默认重排模型，
// 并为已下线但仍被当前知识库引用的模型保留回退选项。

import { useMemo } from 'react';
import type { KnowledgeRetrievalConfig, ModelMetaResponse } from '@/protocol/api';
import type { SelectOption } from '@/shared/components/ui/Select';

export interface ResolvedKnowledgeModelOptions {
  embeddingModels: string[];
  rerankModels: string[];
  hasEmbeddingModels: boolean;
  hasRerankModels: boolean;
  activeEmbeddingOptions: SelectOption[];
  embeddingOptions: SelectOption[];
  rerankOptions: SelectOption[];
  defaultEmbeddingForIngest: string;
  defaultReranker: string | undefined;
}

export function ensureCurrentOption(
  options: SelectOption[],
  currentValue?: string,
  currentLabel = '未命名模型',
): SelectOption[] {
  if (!currentValue || options.some((opt) => opt.value === currentValue)) {
    return options;
  }
  return [
    ...options,
    {
      value: currentValue,
      label: currentLabel,
    },
  ];
}

export type KnowledgeModelCatalogSlice = Pick<Partial<ModelMetaResponse>, 'role_options' | 'model_labels'>;

export function resolveKnowledgeModelOptions(
  catalog: KnowledgeModelCatalogSlice | undefined,
  activeConfig: KnowledgeRetrievalConfig | undefined,
): ResolvedKnowledgeModelOptions {
  const roles = catalog?.role_options ?? [];
  const labelForModel = (id: string) => catalog?.model_labels?.[id] ?? '未命名模型';

  const rerankRole = roles.find((item) => item.kind === 'rerank');
  const rerankModels = rerankRole?.models ?? [];
  const defaultReranker =
    rerankRole?.default_model && rerankModels.includes(rerankRole.default_model)
      ? rerankRole.default_model
      : rerankModels[0];

  const embeddingRole = roles.find((item) => item.kind === 'embedding');
  const embeddingModels = embeddingRole?.models ?? [];
  const activeEmbeddingOptions: SelectOption[] = embeddingModels.map((model) => ({
    value: model,
    label: labelForModel(model),
  }));

  const defaultEmbeddingForIngest =
    activeConfig?.embedding_model && embeddingModels.includes(activeConfig.embedding_model)
      ? activeConfig.embedding_model
      : embeddingRole?.default_model && embeddingModels.includes(embeddingRole.default_model)
        ? embeddingRole.default_model
        : embeddingModels[0] ?? '';

  const rerankOptions = ensureCurrentOption(
    rerankModels.map((model) => ({ value: model, label: labelForModel(model) })),
    activeConfig?.rerank_model,
    activeConfig ? labelForModel(activeConfig.rerank_model) : undefined,
  );

  const embeddingOptions = ensureCurrentOption(
    activeEmbeddingOptions,
    activeConfig?.embedding_model,
    activeConfig ? labelForModel(activeConfig.embedding_model) : undefined,
  );

  return {
    embeddingModels,
    rerankModels,
    hasEmbeddingModels: embeddingModels.length > 0,
    hasRerankModels: rerankModels.length > 0,
    activeEmbeddingOptions,
    embeddingOptions,
    rerankOptions,
    defaultEmbeddingForIngest,
    defaultReranker,
  };
}

export function useKnowledgeModelOptions(
  catalog: KnowledgeModelCatalogSlice | undefined,
  activeConfig: KnowledgeRetrievalConfig | undefined,
): ResolvedKnowledgeModelOptions {
  return useMemo(
    () => resolveKnowledgeModelOptions(catalog, activeConfig),
    [catalog, activeConfig],
  );
}
