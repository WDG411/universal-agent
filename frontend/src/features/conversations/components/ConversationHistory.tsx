// 将扁平消息组织成轮次，独立展示问题、执行过程、正文和来源面板。

import { useState } from 'react';  // 使用 React 的状态和生命周期能力。
import { ChevronDown, Sparkles } from 'lucide-react';  // 使用轻量图标表达操作。
import type { MessageItem } from '@/protocol/api';  // 复用前后端互通的数据契约。
import type { KnowledgeSource } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { ToolCallCard } from '../execution/components/ToolCallCard';  // 引入 ../execution/components/ToolCallCard 提供的能力。
import { buildTurnCitations, type OrderedCitation } from '../citations';  // 引入 ../citations 提供的能力。
import type { ThreadChatRuntime } from '../runtime/reducer';  // 引入 ../runtime/reducer 提供的能力。
import { MarkdownBlock } from './MarkdownBlock';  // 引入 ./MarkdownBlock 提供的能力。
import { SourceDetailDialog } from './SourceCitations';  // 引入 ./SourceCitations 提供的能力。

type ChatTurn = { id: string; user?: MessageItem; replies: MessageItem[] };  // 声明 ChatTurn 的调用入口及其输入约定。
function formatElapsed(milliseconds: number) {  // 声明 formatElapsed 的调用入口及其输入约定。
  if (milliseconds < 1000) return '不到 1 秒';  // 仅在当前条件满足时执行后续逻辑。
  const total = Math.floor(milliseconds / 1000);  // 计算或保存 total。
  const minutes = Math.floor(total / 60);  // 计算或保存 minutes。
  const seconds = total % 60;  // 计算或保存 seconds。
  return minutes ? `${minutes} 分 ${seconds} 秒` : `${seconds} 秒`;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

// 每条用户消息开启一轮，后续助手、进度和工具记录都归属同一轮。
function groupTurns(messages: MessageItem[]): ChatTurn[] {  // 声明 groupTurns 的调用入口及其输入约定。
  const turns: ChatTurn[] = [];  // 计算或保存 turns。
  for (const msg of messages) {  // 补全当前数据结构或表达式的这一项。
    if (msg.role === 'user') {  // 仅在当前条件满足时执行后续逻辑。
      turns.push({ id: msg.id, user: msg, replies: [] });  // 执行 turns.push，更新或消费当前数据。
    } else {  // 前面的条件未满足时处理替代路径。
      if (turns.length === 0) turns.push({ id: msg.id, replies: [] });  // 仅在当前条件满足时执行后续逻辑。
      turns.at(-1)?.replies.push(msg);  // 执行 turns.at，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return turns;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

interface ConversationHistoryProps {  // 定义 ConversationHistoryProps 所使用的字段或可选类型。
  runtime: ThreadChatRuntime;  // 提供 runtime 的值或类型约束。
  kbNameMap: Map<string, string>;  // 提供 kbNameMap 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export function ConversationHistory({ runtime, kbNameMap }: ConversationHistoryProps) {  // 声明 ConversationHistory 的调用入口及其输入约定。
  const [inspectedSources, setInspectedSources] = useState<{  // 从 Hook 取得并跟踪 inspectedSources。
    items: OrderedCitation[];  // 提供 items 的值或类型约束。
    activeId: string;  // 提供 activeId 的值或类型约束。
  } | null>(null);  // 补全当前数据结构或表达式的这一项。
  const turns = groupTurns(runtime.messages);  // 计算或保存 turns。
  const isStreaming = runtime.status === 'streaming';  // 计算或保存 isStreaming。
  const isInterrupted = runtime.pendingInterrupt !== null;  // 计算或保存 isInterrupted。

  return (  // 返回当前状态下的组件内容。
    <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
      <div className="space-y-7">{/* 用容器组织本组内容和布局。 */}
        {turns.map((turn, index) => {  // 补全当前数据结构或表达式的这一项。
          const live = index === turns.length - 1 && (isStreaming || isInterrupted);  // 计算或保存 live。
          const answers = turn.replies.filter((reply) => reply.content.trim() && !reply.tool_calls.length && !reply.progress?.length);  // 计算或保存 answers。
          // 正文到达前展示实时步骤，一旦正文开始显示便折叠过程。
          const showLiveSteps = live && answers.length === 0;  // 计算或保存 showLiveSteps。
          const elapsed = turn.user?.duration_ms;  // 计算或保存 elapsed。
          const summary = live  // 计算或保存 summary。
            ? isInterrupted ? '等待你的回复' : '执行中'  // 补全当前数据结构或表达式的这一项。
            : elapsed != null ? `用时 ${formatElapsed(elapsed)}` : '执行过程';  // 补全当前数据结构或表达式的这一项。
          const steps = turn.replies.filter((reply) => reply.progress?.length || reply.tool_calls.length);  // 计算或保存 steps。
          // 引用的唯一键来自父块 ID，正文和工具卡片据此共用来源面板。
          const sources = new Map<string, KnowledgeSource>();  // 计算或保存 sources。
          for (const reply of turn.replies) {  // 补全当前数据结构或表达式的这一项。
            for (const call of reply.tool_calls) {  // 补全当前数据结构或表达式的这一项。
              for (const source of call.sources ?? []) sources.set(source.parent_id, source);  // 补全当前数据结构或表达式的这一项。
            }  // 结束或衔接当前声明、表达式或组件参数。
          }  // 结束或衔接当前声明、表达式或组件参数。
          const combinedAnswerText = answers.map((reply) => reply.content).join('\n');  // 计算或保存 combinedAnswerText。
          const citations = buildTurnCitations(combinedAnswerText, sources, kbNameMap);  // 计算或保存 citations。
          const openSourceDetail = (parentId: string) => {  // 计算或保存 openSourceDetail。
            if (citations.items.length === 0) return;  // 仅在当前条件满足时执行后续逻辑。
            setInspectedSources({ items: citations.items, activeId: parentId });  // 执行 setInspectedSources，更新或消费当前数据。
          };  // 结束或衔接当前声明、表达式或组件参数。

          return (  // 返回当前状态下的组件内容。
            <div key={turn.id} className="space-y-4">{/* 用容器组织本组内容和布局。 */}
              {turn.user && (  // 补全当前数据结构或表达式的这一项。
                <div className="animate-fade-up flex justify-end">{/* 用容器组织本组内容和布局。 */}
                  <div className="max-w-[78%] whitespace-pre-wrap rounded-2xl rounded-br-md bg-zinc-200/75 px-4 py-2.5 text-[14.5px] leading-relaxed text-zinc-900">{/* 用容器组织本组内容和布局。 */}
                    {turn.user.content}{/* 将表达式计算的值放入当前界面区域。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                </div>  // 结束 div 对应的界面区域。
              )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              {steps.length > 0 && (  // 补全当前数据结构或表达式的这一项。
                <details /* 渲染 details 组件或元素。 */
                  key={showLiveSteps ? 'live' : 'collapsed'} /* 记录保持列表项在刷新和排序后的身份。 */
                  open={showLiveSteps} /* 提供 open 的值或类型约束。 */
                  className="group/execution ml-10" /* 设置保持组件基础样式并合并局部样式。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 rounded py-1 text-sm text-zinc-500 hover:text-zinc-800">{/* 渲染 summary 组件或元素。 */}
                    <span>{summary}</span>{/* 渲染行内文字或图标。 */}
                    <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 group-open/execution:rotate-180" />{/* 渲染 ChevronDown 组件或元素。 */}
                  </summary>{/* 结束 summary 对应的界面区域。 */}
                  <div className="mt-1 space-y-4 border-t border-zinc-200/80 py-3">{/* 用容器组织本组内容和布局。 */}
                    {steps.map((reply) => (  // 补全当前数据结构或表达式的这一项。
                      <div key={reply.id} className="space-y-2">{/* 用容器组织本组内容和布局。 */}
                        {reply.progress?.map((item) => (  // 补全当前数据结构或表达式的这一项。
                          <p key={item.progress_id} className="whitespace-pre-wrap break-words text-sm leading-relaxed text-zinc-800">{/* 呈现说明或提示文本。 */}
                            {item.text}{/* 将表达式计算的值放入当前界面区域。 */}
                          </p>  // 结束 p 对应的界面区域。
                        ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        {reply.tool_calls.map((call) => (  // 补全当前数据结构或表达式的这一项。
                          <ToolCallCard /* 渲染 ToolCallCard 组件或元素。 */
                            key={call.tool_call_id} /* 设置保持列表项在刷新和排序后的身份。 */
                            call={call} /* 提供 call 的值或类型约束。 */
                            running={live && isStreaming} /* 提供 running 的值或类型约束。 */
                            waiting={live && call.name === 'ask_human' &&  // 提供 waiting 的值或类型约束。
                              runtime.pendingInterrupt?.payload.question === call.args.question &&  // 补全当前数据结构或表达式的这一项。
                              runtime.pendingInterrupt !== null} /* 补全当前数据结构或表达式的这一项。 */
                            onInspectSource={(source) => openSourceDetail(source.parent_id)} /* 将 onInspectSource 交给此控件处理交互。 */
                          />  // 结束或衔接当前声明、表达式或组件参数。
                        ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      </div>  // 结束 div 对应的界面区域。
                    ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                </details>  // 结束 details 对应的界面区域。
              )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              {!steps.length && !live && elapsed != null && (  // 补全当前数据结构或表达式的这一项。
                <p className="ml-10 text-sm text-zinc-500">{summary}</p>  // 呈现说明或提示文本。
              )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              {answers.map((reply) => (  // 补全当前数据结构或表达式的这一项。
                <div key={reply.id} className="animate-fade-up flex items-start gap-3.5">{/* 用容器组织本组内容和布局。 */}
                  <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-xl border border-zinc-200 bg-white text-zinc-900 shadow-2xs">{/* 用容器组织本组内容和布局。 */}
                    <Sparkles className="h-3.5 w-3.5" />{/* 渲染 Sparkles 组件或元素。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                  <div className="min-w-0 flex-1 pt-0.5">{/* 用容器组织本组内容和布局。 */}
                    <MarkdownBlock /* 渲染 MarkdownBlock 组件或元素。 */
                      content={reply.content} /* 设置面向用户的正文或流片段。 */
                      sources={sources} /* 提供 sources 的值或类型约束。 */
                      sourceNumbers={citations.numberById} /* 提供 sourceNumbers 的值或类型约束。 */
                      kbNameMap={kbNameMap} /* 提供 kbNameMap 的值或类型约束。 */
                      onInspectSource={openSourceDetail} /* 将 onInspectSource 交给此控件处理交互。 */
                    />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}
                </div>  // 结束 div 对应的界面区域。
              ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
            </div>  // 结束 div 对应的界面区域。
          );  // 结束或衔接当前声明、表达式或组件参数。
        })}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        {isStreaming && !turns.at(-1)?.replies.some(  // 补全当前数据结构或表达式的这一项。
          (reply) => reply.content.trim() || reply.progress?.length || reply.tool_calls.length,  // 补全当前数据结构或表达式的这一项。
        ) && (  // 补全当前数据结构或表达式的这一项。
            <div className="animate-fade-up flex items-start gap-3.5">{/* 用容器组织本组内容和布局。 */}
              <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-xl border border-zinc-200 bg-white text-zinc-900 shadow-2xs">{/* 用容器组织本组内容和布局。 */}
                <Sparkles className="h-3.5 w-3.5 animate-pulse text-indigo-600" />{/* 渲染 Sparkles 组件或元素。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
              <div className="flex items-center gap-1.5 pt-2">{/* 用容器组织本组内容和布局。 */}
                <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-zinc-400 [animation-delay:-0.2s]" />{/* 渲染行内文字或图标。 */}
                <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-zinc-400 [animation-delay:-0.1s]" />{/* 渲染行内文字或图标。 */}
                <span className="h-1.5 w-1.5 animate-bounce rounded-full bg-zinc-400" />{/* 渲染行内文字或图标。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
            </div>  // 结束 div 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        {runtime.errorMessage && (  // 补全当前数据结构或表达式的这一项。
          <div className="animate-fade-up rounded-2xl border border-red-200 bg-red-50/80 px-4 py-3 text-xs text-red-700">{/* 用容器组织本组内容和布局。 */}
            {runtime.errorMessage}{/* 将表达式计算的值放入当前界面区域。 */}
          </div>  // 结束 div 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
      <SourceDetailDialog /* 渲染 SourceDetailDialog 组件或元素。 */
        items={inspectedSources?.items ?? []} /* 提供 items 的值或类型约束。 */
        activeId={inspectedSources?.activeId ?? null} /* 提供 activeId 的值或类型约束。 */
        onSelectId={(parentId) =>  // 将 onSelectId 交给此控件处理交互。
          setInspectedSources((prev) => (prev ? { ...prev, activeId: parentId } : null))  // 执行 setInspectedSources，更新或消费当前数据。
        } /* 结束或衔接当前声明、表达式或组件参数。 */
        onClose={() => setInspectedSources(null)} /* 将 onClose 交给此控件处理交互。 */
      />{/* 结束或衔接当前声明、表达式或组件参数。 */}
    </>  // 结束当前 JSX 片段。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
