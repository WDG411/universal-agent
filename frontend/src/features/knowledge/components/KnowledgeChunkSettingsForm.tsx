// 知识库默认分块与向量模型预设表单子组件。

import type { FormEvent } from 'react';
import type { ChunkStrategy } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { Select, type SelectOption } from '@/shared/components/ui/Select';

const CHUNK_STRATEGY_OPTIONS = [
  {
    value: 'parent_child_markdown',
    label: '父子分块（按章节层级切分）',
    description: '适用于带标题层级的文档，兼顾精准检索与完整上下文',
  },
  {
    value: 'recursive_character',
    label: '固定窗口递归字符切分',
    description: '适用于无明确标题层级的纯文本资料',
  },
];

export interface ChunkDraft {
  kbId: string;
  strategy: ChunkStrategy;
  size: string;
  overlap: string;
  embeddingModel: string;
}

export interface KnowledgeChunkSettingsFormProps {
  draft: ChunkDraft;
  disabled: boolean;
  isSaving: boolean;
  hasChanges: boolean;
  hasEmbeddingModels: boolean;
  embeddingOptions: SelectOption[];
  onChange: (next: ChunkDraft) => void;
  onSubmit: (event: FormEvent<HTMLFormElement>) => void;
}

export function KnowledgeChunkSettingsForm({
  draft,
  disabled,
  isSaving,
  hasChanges,
  hasEmbeddingModels,
  embeddingOptions,
  onChange,
  onSubmit,
}: KnowledgeChunkSettingsFormProps) {
  return (
    <form onSubmit={onSubmit}>
      <fieldset
        disabled={disabled}
        className="grid grid-cols-1 gap-4 rounded-2xl border border-outline-variant bg-surface-container-lowest p-4 shadow-subtle sm:grid-cols-2 sm:gap-5 sm:p-5 dark:bg-surface-container-low"
      >
        <div>
          <div className="mb-1.5 text-xs font-medium text-on-surface">文档切分模式</div>
          <Select
            value={draft.strategy}
            onValueChange={(value) => onChange({ ...draft, strategy: value as ChunkStrategy })}
            options={CHUNK_STRATEGY_OPTIONS}
          />
        </div>
        <div>
          <div className="mb-1.5 text-xs font-medium text-on-surface">默认向量模型（选填）</div>
          <Select
            value={draft.embeddingModel}
            disabled={!hasEmbeddingModels}
            placeholder={hasEmbeddingModels ? '入库时选择或沿用默认职责' : '尚未配置向量模型'}
            options={embeddingOptions}
            onValueChange={(value) => onChange({ ...draft, embeddingModel: value })}
          />
        </div>
        <label className="text-xs font-medium text-on-surface">
          子块最大长度
          <Input
            className="mt-1.5"
            type="number"
            min={128}
            max={2000}
            required
            value={draft.size}
            onChange={(event) => onChange({ ...draft, size: event.target.value })}
          />
        </label>
        <label className="text-xs font-medium text-on-surface">
          子块重叠长度
          <Input
            className="mt-1.5"
            type="number"
            min={0}
            max={500}
            required
            value={draft.overlap}
            onChange={(event) => onChange({ ...draft, overlap: event.target.value })}
          />
        </label>
        <div className="flex flex-wrap items-center justify-between gap-3 sm:col-span-2">
          <p className="text-xs text-on-surface-variant">仅作为新文档入库预设，单份文档确认入库时可独立选择向量模型</p>
          <Button type="submit" size="sm" disabled={!hasChanges}>
            {isSaving ? '保存中…' : '保存入库设置'}
          </Button>
        </div>
      </fieldset>
    </form>
  );
}
