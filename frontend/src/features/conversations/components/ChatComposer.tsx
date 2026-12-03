// 管理消息草稿、键盘提交、知识库挂载和模型配置。运行交给工作区。

import { useState, type KeyboardEvent, type ReactNode } from 'react';  // 使用 React 的状态和生命周期能力。
import { ArrowUp, BookOpen, Square, X } from 'lucide-react';  // 使用轻量图标表达操作。
import { motion } from 'motion/react';  // 为界面状态转换提供动画。
import type { KnowledgeBaseItem, ModelRole, ModelSelections } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。
import { KnowledgePicker } from './KnowledgePicker';  // 引入 ./KnowledgePicker 提供的能力。
import { RoleModelSelector } from './RoleModelSelector';  // 引入 ./RoleModelSelector 提供的能力。

export interface ComposerOptions {  // 定义 ComposerOptions 所使用的字段或可选类型。
  models: ModelSelections;  // 提供 models 的值或类型约束。
  modelPreferencesPending: boolean;
  attachedEmbeddingModels: string[];  // 提供 attachedEmbeddingModels 的值或类型约束。
  embeddingConflict: boolean;  // 提供 embeddingConflict 的值或类型约束。
  knowledgeBases: KnowledgeBaseItem[];  // 提供 knowledgeBases 的值或类型约束。
  attachedKbIds: string[];  // 提供 attachedKbIds 的值或类型约束。
  onSelectModel: (role: ModelRole, model?: string) => void;  // 将 onSelectModel 交给此控件处理交互。
  onToggleKnowledgeBase: (kbId: string) => void;  // 将 onToggleKnowledgeBase 交给此控件处理交互。
  onOpenKnowledgeWorkspace: () => void;  // 将 onOpenKnowledgeWorkspace 交给此控件处理交互。
  onSendMessage: (content: string) => void;  // 将 onSendMessage 交给此控件处理交互。
  onStopStreaming: () => void;  // 将 onStopStreaming 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

interface ChatComposerProps extends ComposerOptions {  // 定义 ChatComposerProps 所使用的字段或可选类型。
  voiceControls?: ReactNode;
  isStreaming: boolean;  // 提供 isStreaming 的值或类型约束。
  isInterrupted: boolean;  // 提供 isInterrupted 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export function ChatComposer({  // 声明 ChatComposer 的调用入口及其输入约定。
  models, attachedEmbeddingModels, embeddingConflict, knowledgeBases, attachedKbIds,  // 补全当前数据结构或表达式的这一项。
  modelPreferencesPending,
  onSelectModel, onToggleKnowledgeBase, onOpenKnowledgeWorkspace, onSendMessage,  // 补全当前数据结构或表达式的这一项。
  onStopStreaming, isStreaming, isInterrupted, voiceControls,  // 补全当前数据结构或表达式的这一项。
}: ChatComposerProps) {  // 补全当前数据结构或表达式的这一项。
  const [input, setInput] = useState('');  // 从 Hook 取得并跟踪正在编辑的输入值。
  const attachedKbs = knowledgeBases.filter((kb) => attachedKbIds.includes(kb.kb_id));  // 计算或保存 attachedKbs。

  // 发送有效草稿后清空输入。生成中或等待人工输入时阻止新提交。
  function handleSend() {  // 声明 handleSend 的调用入口及其输入约定。
    const content = input.trim();  // 计算或保存面向用户的正文或流片段。
    if (content && !isStreaming && !isInterrupted && !modelPreferencesPending) {
      setInput('');  // 执行 setInput，更新或消费当前数据。
      onSendMessage(content);  // 执行 onSendMessage，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  // 让中文输入法的合成 Enter 保持确认候选词，普通 Enter 才触发发送。
  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {  // 声明 handleKeyDown 的调用入口及其输入约定。
    if (event.nativeEvent.isComposing) return;  // 仅在当前条件满足时执行后续逻辑。
    if (event.key === 'Enter' && !event.shiftKey) {  // 仅在当前条件满足时执行后续逻辑。
      event.preventDefault();  // 执行 event.preventDefault，更新或消费当前数据。
      handleSend();  // 执行 handleSend，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <motion.div /* 渲染 motion.div 组件或元素。 */
      key="composer" /* 设置保持列表项在刷新和排序后的身份。 */
      initial={{ opacity: 0, y: 8 }} /* 提供 initial 的值或类型约束。 */
      animate={{ opacity: 1, y: 0 }} /* 提供 animate 的值或类型约束。 */
      exit={{ opacity: 0, y: 8 }} /* 提供 exit 的值或类型约束。 */
      transition={{ duration: 0.16 }} /* 提供 transition 的值或类型约束。 */
      className={cn(isInterrupted && 'mt-2', 'rounded-2xl border border-slate-200/90 bg-white p-2.5 shadow-[0_4px_18px_rgba(15,23,42,0.05)] transition-all focus-within:border-blue-400/80 focus-within:ring-4 focus-within:ring-blue-500/10 focus-within:shadow-[0_6px_24px_rgba(37,99,235,0.08)]')} /* 记录保持组件基础样式并合并局部样式。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      {attachedKbs.length > 0 && (  // 补全当前数据结构或表达式的这一项。
        <div className="mb-1.5 flex flex-wrap items-center gap-1.5 px-1.5 pt-0.5">{/* 用容器组织本组内容和布局。 */}
          {attachedKbs.map((kb) => (  // 补全当前数据结构或表达式的这一项。
            <span /* 渲染行内文字或图标。 */
              key={kb.kb_id} /* 设置保持列表项在刷新和排序后的身份。 */
              className="inline-flex items-center gap-1 rounded-lg border border-emerald-200 bg-emerald-50/70 px-2 py-0.5 text-[11px] font-medium text-emerald-800" /* 设置保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <BookOpen className="h-3 w-3 text-emerald-600" />{/* 渲染 BookOpen 组件或元素。 */}
              <span>{kb.name}</span>{/* 渲染行内文字或图标。 */}
              <button /* 显示可操作按钮。 */
                type="button" /* 设置声明控件语义或载荷类型。 */
                onClick={() => onToggleKnowledgeBase(kb.kb_id)} /* 设置在用户点击时触发动作。 */
                className="ml-0.5 rounded p-0.5 text-emerald-600 hover:bg-emerald-100 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <X className="h-2.5 w-2.5" />{/* 渲染 X 组件或元素。 */}
              </button>{/* 结束 button 对应的界面区域。 */}
            </span>  // 结束 span 对应的界面区域。
          ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>  // 结束 div 对应的界面区域。
      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

      <textarea /* 渲染 textarea 组件或元素。 */
        value={input} /* 设置控件的当前值。 */
        onChange={(e) => setInput(e.target.value)} /* 设置输入值变化时更新上层状态。 */
        onKeyDown={handleKeyDown} /* 将 onKeyDown 交给此控件处理交互。 */
        rows={2} /* 提供 rows 的值或类型约束。 */
        disabled={isStreaming || isInterrupted} /* 设置当前是否禁止交互。 */
        placeholder={isInterrupted ? '请先回答上方的问题' : '发消息…'} /* 提供 placeholder 的值或类型约束。 */
        className="max-h-40 w-full resize-none bg-transparent px-2 py-1 text-sm leading-relaxed text-zinc-900 placeholder:text-zinc-400 focus:outline-none disabled:cursor-not-allowed disabled:text-zinc-400" /* 记录保持组件基础样式并合并局部样式。 */
      />{/* 结束或衔接当前声明、表达式或组件参数。 */}

      <div className="mt-1.5 flex items-center justify-between px-1">{/* 用容器组织本组内容和布局。 */}
        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          <KnowledgePicker /* 渲染 KnowledgePicker 组件或元素。 */
            knowledgeBases={knowledgeBases} /* 提供 knowledgeBases 的值或类型约束。 */
            selectedKbIds={attachedKbIds} /* 提供 selectedKbIds 的值或类型约束。 */
            disabled={isStreaming} /* 设置当前是否禁止交互。 */
            onToggleKb={onToggleKnowledgeBase} /* 将 onToggleKb 交给此控件处理交互。 */
            onOpenWorkspace={onOpenKnowledgeWorkspace} /* 将 onOpenWorkspace 交给此控件处理交互。 */
          />{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          {voiceControls}
          <RoleModelSelector /* 渲染 RoleModelSelector 组件或元素。 */
            models={models} /* 提供 models 的值或类型约束。 */
            disabled={modelPreferencesPending}
            attachedEmbeddingModels={attachedEmbeddingModels} /* 提供 attachedEmbeddingModels 的值或类型约束。 */
            embeddingConflict={embeddingConflict} /* 提供 embeddingConflict 的值或类型约束。 */
            inProgress={isStreaming || isInterrupted} /* 提供 inProgress 的值或类型约束。 */
            onChange={onSelectModel} /* 设置输入值变化时更新上层状态。 */
          />{/* 结束或衔接当前声明、表达式或组件参数。 */}
          {isStreaming ? (  // 补全当前数据结构或表达式的这一项。
            <button /* 显示可操作按钮。 */
              type="button" /* 设置声明控件语义或载荷类型。 */
              onClick={onStopStreaming} /* 设置在用户点击时触发动作。 */
              title="停止生成" /* 设置用于标题或弹窗的简短名称。 */
              className="flex h-8 w-8 items-center justify-center rounded-full bg-zinc-900 text-white transition-all hover:bg-zinc-700 active:scale-95 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <Square className="h-3 w-3 fill-current" />{/* 渲染 Square 组件或元素。 */}
            </button>  // 结束 button 对应的界面区域。
          ) : (  // 补全当前数据结构或表达式的这一项。
            <button /* 显示可操作按钮。 */
              type="button" /* 设置声明控件语义或载荷类型。 */
              onClick={handleSend} /* 设置在用户点击时触发动作。 */
              disabled={isInterrupted || modelPreferencesPending || !input.trim()}
              title="发送" /* 设置用于标题或弹窗的简短名称。 */
              className="flex h-8 w-8 items-center justify-center rounded-full bg-gradient-to-r from-blue-600 to-indigo-600 text-white shadow-[0_4px_12px_rgba(37,99,235,0.28)] transition-all hover:from-blue-700 hover:to-indigo-700 active:scale-95 disabled:cursor-not-allowed disabled:from-slate-200 disabled:to-slate-200 disabled:text-slate-400 disabled:shadow-none cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <ArrowUp className="h-4 w-4" />{/* 渲染 ArrowUp 组件或元素。 */}
            </button>  // 结束 button 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
    </motion.div>  // 结束 motion.div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
