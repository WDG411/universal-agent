// 知识库检索策略配置面板：管理多查询检索、混合检索、Rerank 精排与 Top-K 参数。

import { useState } from 'react';
import type { KnowledgeBaseItem } from '@/protocol/api';
import { Input } from '@/shared/components/ui/Input';
import { Select, type SelectOption } from '@/shared/components/ui/Select';
import { Switch } from '@/shared/components/ui/Switch';
import { clampKnowledgeTopK } from './knowledgeViewHelpers';

interface KnowledgeRetrievalSettingsProps {
  kb: KnowledgeBaseItem;
  isUpdating: boolean;
  defaultReranker?: string;
  rerankOptions: SelectOption[];
  hasRerankModels: boolean;
  onPatchConfig: (patch: Partial<KnowledgeBaseItem['config']>) => void;
}

export function KnowledgeRetrievalSettings({
  kb,
  isUpdating,
  defaultReranker,
  rerankOptions,
  hasRerankModels,
  onPatchConfig,
}: KnowledgeRetrievalSettingsProps) {
  const [topKDraft, setTopKDraft] = useState<{ kbId: string; value: string }>();

  return (
    <div className="space-y-5 rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 shadow-subtle sm:p-6 dark:bg-surface-container-low">
      <div className="flex items-center justify-between gap-4">
        <div>
          <div className="text-xs font-semibold text-on-surface">多查询检索</div>
          <p className="mt-0.5 text-[11px] text-on-surface-variant">
            改写术语或拆分复合问题，和原问题一起检索，开启后会增加一次模型调用
          </p>
        </div>
        <Switch
          aria-label="多查询检索"
          checked={kb.config.query_strategy === 'multi_query'}
          disabled={isUpdating}
          onCheckedChange={(checked) =>
            onPatchConfig({ query_strategy: checked ? 'multi_query' : 'single' })
          }
        />
      </div>
      <div className="border-t border-outline-variant/70 pt-4">
        <div className="flex items-center justify-between gap-4 py-2">
          <div>
            <div className="text-xs font-semibold text-on-surface">
              开启 Milvus 稠密向量 + 中文 BM25 双路混合检索
            </div>
            <div className="mt-0.5 text-[11px] text-on-surface-variant">
              兼顾语义相似性与专业术语精确字面匹配（BM25BuiltInFunction chinese）
            </div>
          </div>
          <Switch
            checked={kb.config.hybrid_bm25}
            onCheckedChange={(checked) => onPatchConfig({ hybrid_bm25: checked })}
          />
        </div>

        <div className="mt-3 flex items-center justify-between gap-4 py-2">
          <div>
            <div className="text-xs font-semibold text-on-surface">
              开启 Cross-Encoder 精排重打分 (Rerank)
            </div>
            <div className="mt-0.5 text-[11px] text-on-surface-variant">
              用原问题精排来自已启用文档的候选，返回前 {kb.config.top_k} 个父块
            </div>
          </div>
          <Switch
            checked={kb.config.rerank_enabled}
            disabled={isUpdating || (!kb.config.rerank_enabled && !defaultReranker)}
            onCheckedChange={(checked) => onPatchConfig({
              rerank_enabled: checked,
              rerank_model: checked ? defaultReranker : '',
            })}
          />
        </div>

        <div className="mt-3 grid grid-cols-1 gap-4 sm:grid-cols-2">
          {kb.config.rerank_enabled && (
            <div>
              <label className="mb-1.5 block text-xs font-medium text-on-surface">
                Rerank 精排模型
              </label>
              <Select
                value={kb.config.rerank_model}
                disabled={isUpdating || !hasRerankModels}
                onValueChange={(val) => onPatchConfig({ rerank_model: val })}
                options={rerankOptions}
              />
            </div>
          )}
          <div>
            <label className="mb-1.5 block text-xs font-medium text-on-surface">
              最终召回父块数 (Top-K)
            </label>
            <div className="flex items-center gap-2">
              <Input
                type="number"
                min={1}
                max={20}
                value={
                  topKDraft?.kbId === kb.kb_id
                    ? topKDraft.value
                    : String(kb.config.top_k)
                }
                onChange={(e) =>
                  setTopKDraft({ kbId: kb.kb_id, value: e.target.value })
                }
                onBlur={() => {
                  if (topKDraft?.kbId !== kb.kb_id) return;
                  const clamped = clampKnowledgeTopK(topKDraft.value);
                  setTopKDraft(undefined);
                  if (clamped !== kb.config.top_k) {
                    onPatchConfig({ top_k: clamped });
                  }
                }}
                onKeyDown={(e) => {
                  if (e.nativeEvent.isComposing) return;
                  if (e.key === 'Enter') {
                    e.currentTarget.blur();
                  }
                }}
              />
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
