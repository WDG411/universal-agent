// 对比知识库默认配置与可选的模型建议。点击确认才提交后台向量化。

import { useState, type FormEvent } from 'react';  // 使用 React 的状态和生命周期能力。
import { Sparkles } from 'lucide-react';  // 使用轻量图标表达操作。
import { toast } from 'sonner';  // 向用户显示异步操作反馈。
import type { ChunkingConfig, KnowledgeDocumentItem } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { ApiError } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { DialogContent, DialogRoot } from '@/shared/components/ui/Dialog';  // 引入 @/shared/components/ui/Dialog 提供的能力。
import { useIngestKnowledgeDocument, useRecommendDocumentChunking } from '../api';  // 引入 ../api 提供的能力。

function ChunkingSummary({ config }: { config: ChunkingConfig }) {  // 声明 ChunkingSummary 的调用入口及其输入约定。
  const label = config.chunk_strategy === 'parent_child_markdown' ? '按章节做父子分块' : '固定窗口递归切分';  // 计算或保存 label。
  return (  // 返回当前状态下的组件内容。
    <span className="mt-1 block text-xs leading-relaxed text-zinc-600">{/* 渲染行内文字或图标。 */}
      {label} · 子块 {config.child_chunk_size} 字符 · 重叠 {config.child_chunk_overlap} 字符{/* 将表达式计算的值放入当前界面区域。 */}
    </span>  // 结束 span 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

interface DocumentIngestDialogProps {  // 定义 DocumentIngestDialogProps 所使用的字段或可选类型。
  document: KnowledgeDocumentItem;  // 提供 document 的值或类型约束。
  defaults: ChunkingConfig;  // 提供 defaults 的值或类型约束。
  embeddingModel: string;  // 提供 embeddingModel 的值或类型约束。
  onClose: () => void;  // 将 onClose 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

export function DocumentIngestDialog({ document, defaults, embeddingModel, onClose }: DocumentIngestDialogProps) {  // 声明 DocumentIngestDialog 的调用入口及其输入约定。
  const advisor = useRecommendDocumentChunking();  // 从 Hook 取得并跟踪 advisor。
  const ingest = useIngestKnowledgeDocument();  // 从 Hook 取得并跟踪 ingest。
  const [useRecommendation, setUseRecommendation] = useState(false);  // 从 Hook 取得并跟踪 useRecommendation。
  const suggestion = advisor.data;  // 计算或保存 suggestion。
  // 仅待入库文档允许提交。判断服务端状态可以兼容另一个页面先确认的情况。
  const canSubmit = !ingest.isPending && document.status === 'uploaded';  // 计算或保存 canSubmit。

  // 选中建议时才传分块覆盖值，其余情况由服务端读取库默认配置。
  function confirmIngestion(event: FormEvent<HTMLFormElement>) {  // 声明 confirmIngestion 的调用入口及其输入约定。
    event.preventDefault();  // 执行 event.preventDefault，更新或消费当前数据。
    if (!canSubmit || (useRecommendation && !suggestion)) return;  // 仅在当前条件满足时执行后续逻辑。
    ingest.mutate(  // 执行 ingest.mutate，更新或消费当前数据。
      { doc_id: document.doc_id, chunking: useRecommendation ? suggestion?.chunking : undefined },  // 补全当前数据结构或表达式的这一项。
      {  // 结束或衔接当前声明、表达式或组件参数。
        onSuccess: () => {  // 记录在请求成功后更新界面或缓存。
          toast.success(`「${document.name}」已提交入库`);  // 执行 toast.success，更新或消费当前数据。
          onClose();  // 执行 onClose，更新或消费当前数据。
        },  // 结束或衔接当前声明、表达式或组件参数。
      },  // 结束或衔接当前声明、表达式或组件参数。
    );  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <DialogRoot open onOpenChange={(open) => { if (!open) onClose(); }}>{/* 渲染 DialogRoot 组件或元素。 */}
      <DialogContent title="确认文档入库" description={document.name} className="max-h-[90dvh] w-[calc(100%-2rem)] overflow-auto break-words">{/* 渲染 DialogContent 组件或元素。 */}
        <form onSubmit={confirmIngestion} className="space-y-4">{/* 建立用户输入和提交的表单。 */}
          <fieldset disabled={!canSubmit} className="space-y-2">{/* 渲染 fieldset 组件或元素。 */}
            <legend className="mb-2 text-xs font-medium text-zinc-700">分块策略</legend>{/* 渲染 legend 组件或元素。 */}
            <label className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-zinc-200 p-3 text-sm">{/* 标注输入项并关联控件。 */}
              <input /* 渲染 input 组件或元素。 */
                className="mt-0.5 accent-indigo-600" /* 设置保持组件基础样式并合并局部样式。 */
                type="radio" /* 设置声明控件语义或载荷类型。 */
                name="chunking" /* 提供 name 的值或类型约束。 */
                checked={!useRecommendation} /* 提供 checked 的值或类型约束。 */
                onChange={() => setUseRecommendation(false)} /* 设置输入值变化时更新上层状态。 */
              />{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <span>{/* 渲染行内文字或图标。 */}
                <span className="font-medium">使用知识库默认</span>{/* 渲染行内文字或图标。 */}
                <ChunkingSummary config={defaults} />{/* 渲染 ChunkingSummary 组件或元素。 */}
              </span>{/* 结束 span 对应的界面区域。 */}
            </label>{/* 结束 label 对应的界面区域。 */}
            {suggestion ? (  // 补全当前数据结构或表达式的这一项。
              <label className="flex cursor-pointer items-start gap-2.5 rounded-xl border border-zinc-200 p-3 text-sm">{/* 标注输入项并关联控件。 */}
                <input /* 渲染 input 组件或元素。 */
                  className="mt-0.5 accent-indigo-600" /* 设置保持组件基础样式并合并局部样式。 */
                  type="radio" /* 设置声明控件语义或载荷类型。 */
                  name="chunking" /* 提供 name 的值或类型约束。 */
                  checked={useRecommendation} /* 提供 checked 的值或类型约束。 */
                  onChange={() => setUseRecommendation(true)} /* 设置输入值变化时更新上层状态。 */
                />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <span>{/* 渲染行内文字或图标。 */}
                  <span className="font-medium">使用模型建议</span>{/* 渲染行内文字或图标。 */}
                  <ChunkingSummary config={suggestion.chunking} />{/* 渲染 ChunkingSummary 组件或元素。 */}
                  <span className="mt-2 block text-xs leading-relaxed text-zinc-600">{suggestion.reason}</span>{/* 渲染行内文字或图标。 */}
                </span>{/* 结束 span 对应的界面区域。 */}
              </label>  // 结束 label 对应的界面区域。
            ) : (  // 补全当前数据结构或表达式的这一项。
              <Button /* 渲染 Button 组件或元素。 */
                type="button" /* 设置声明控件语义或载荷类型。 */
                variant="outline" /* 提供 variant 的值或类型约束。 */
                size="sm" /* 提供 size 的值或类型约束。 */
                disabled={advisor.isPending || !canSubmit} /* 设置当前是否禁止交互。 */
                onClick={() => advisor.mutate({ doc_id: document.doc_id })} /* 记录在用户点击时触发动作。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <Sparkles className="h-3.5 w-3.5" />{/* 渲染 Sparkles 组件或元素。 */}
                {advisor.isPending ? '正在生成建议…' : advisor.isError ? '重新生成建议' : '生成分块建议'}{/* 将表达式计算的值放入当前界面区域。 */}
              </Button>  // 结束 Button 对应的界面区域。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
            {advisor.isError && (  // 补全当前数据结构或表达式的这一项。
              <p role="status" className="text-xs leading-relaxed text-zinc-600">{/* 呈现说明或提示文本。 */}
                {advisor.error instanceof ApiError ? advisor.error.message : '生成建议失败，可以继续使用默认配置。'}{/* 将表达式计算的值放入当前界面区域。 */}
              </p>  // 结束 p 对应的界面区域。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </fieldset>{/* 结束 fieldset 对应的界面区域。 */}
          <p className="text-xs text-zinc-500">向量模型 · {embeddingModel}</p>{/* 呈现说明或提示文本。 */}
          {ingest.isError && (  // 补全当前数据结构或表达式的这一项。
            <p role="alert" className="text-xs leading-relaxed text-red-600">{/* 呈现说明或提示文本。 */}
              {ingest.error instanceof ApiError ? ingest.error.message : '提交入库失败，请重试。'}{/* 将表达式计算的值放入当前界面区域。 */}
            </p>  // 结束 p 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <div className="flex justify-end gap-2">{/* 用容器组织本组内容和布局。 */}
            <Button type="button" size="sm" variant="outline" onClick={onClose}>稍后入库</Button>{/* 渲染 Button 组件或元素。 */}
            <Button type="submit" size="sm" disabled={!canSubmit}>{/* 渲染 Button 组件或元素。 */}
              {ingest.isPending ? '正在提交…' : canSubmit ? '开始入库' : '已提交入库'}{/* 将表达式计算的值放入当前界面区域。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </form>{/* 结束 form 对应的界面区域。 */}
      </DialogContent>{/* 结束 DialogContent 对应的界面区域。 */}
    </DialogRoot>  // 结束 DialogRoot 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
