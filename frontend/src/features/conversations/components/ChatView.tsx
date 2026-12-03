// 组合会话标题、历史、人工输入卡片和输入框。运行数据由会话状态仓库提供。

import { useMemo } from 'react';
import {  // 导入下方列出的共享依赖。
  ArrowUpRight,  // 补全当前数据结构或表达式的这一项。
  BookOpen,  // 补全当前数据结构或表达式的这一项。
  Compass,  // 补全当前数据结构或表达式的这一项。
  Cpu,  // 补全当前数据结构或表达式的这一项。
  PanelRight,  // 补全当前数据结构或表达式的这一项。
  SquarePen,  // 补全当前数据结构或表达式的这一项。
} from 'lucide-react';  // 使用这段固定文本、标签或类名。
import { AnimatePresence } from 'motion/react';  // 为界面状态转换提供动画。
import type { ResumeDecision } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { NodeStatusBar } from '@/features/conversations/execution/components/NodeStatusBar';  // 引入 @/features/conversations/execution/components/NodeStatusBar 提供的能力。
import { HitlInterruptRenderer } from '@/features/conversations/hitl/registry';  // 引入 @/features/conversations/hitl/registry 提供的能力。
import { BrandLogo } from '@/shared/components/ui/BrandLogo';  // 复用统一品牌标识。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。
import { EMPTY_THREAD_RUNTIME } from '../runtime/reducer';  // 引入 ../runtime/reducer 提供的能力。
import { useChatStore } from '../runtime/store';  // 引入 ../runtime/store 提供的能力。
import { groupTurns, isAnswer } from '../turns';
import { VoiceControls } from '../voice/VoiceControls';
import { ChatComposer, type ComposerOptions } from './ChatComposer';  // 引入 ./ChatComposer 提供的能力。
import { ConversationHistory } from './ConversationHistory';  // 引入 ./ConversationHistory 提供的能力。
import { ConversationNavigator, type ConversationNavigatorItem } from './ConversationNavigator';
import { useConversationScroll } from './useConversationScroll';

interface ChatViewProps extends ComposerOptions {  // 定义 ChatViewProps 所使用的字段或可选类型。
  accountId?: number;
  threadId?: string;  // 提供 threadId 的值或类型约束。
  threadTitle?: string;  // 提供 threadTitle 的值或类型约束。
  isInspectorOpen: boolean;  // 提供 isInspectorOpen 的值或类型约束。
  onToggleInspector: () => void;  // 将 onToggleInspector 交给此控件处理交互。
  onCreateFirstThread: () => void;  // 将 onCreateFirstThread 交给此控件处理交互。
  onResumeInterrupt: (interruptId: string, decision: ResumeDecision) => void;  // 将 onResumeInterrupt 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

const ORCHESTRATOR_PROMPTS = [  // 计算或保存 ORCHESTRATOR_PROMPTS。
  {
    icon: Cpu,
    label: '架构选型',
    text: '对比同步阻塞与异步事件循环的适用场景，给出选型建议',
  },
  {
    icon: Compass,
    label: '交互规划',
    text: '帮我规划一个周末两日游方案，先问问我的偏好',
  },
  {
    icon: BookOpen,
    label: '知识检索',
    text: '检索架构规范库中关于 SSE 事件与 HITL 恢复的约定',
  },
] as const;  // 结束或衔接当前声明、表达式或组件参数。

export function ChatView({  // 声明 ChatView 的调用入口及其输入约定。
  accountId,
  threadId,  // 补全当前数据结构或表达式的这一项。
  threadTitle,  // 补全当前数据结构或表达式的这一项。
  models,  // 补全当前数据结构或表达式的这一项。
  modelPreferencesPending,
  attachedEmbeddingModels,  // 补全当前数据结构或表达式的这一项。
  embeddingConflict,  // 补全当前数据结构或表达式的这一项。
  knowledgeBases = [],  // 提供 knowledgeBases 的值或类型约束。
  attachedKbIds = [],  // 提供 attachedKbIds 的值或类型约束。
  onSelectModel,  // 补全当前数据结构或表达式的这一项。
  onToggleKnowledgeBase,  // 补全当前数据结构或表达式的这一项。
  onOpenKnowledgeWorkspace,  // 补全当前数据结构或表达式的这一项。
  isInspectorOpen,  // 补全当前数据结构或表达式的这一项。
  onToggleInspector,  // 补全当前数据结构或表达式的这一项。
  onCreateFirstThread,  // 补全当前数据结构或表达式的这一项。
  onSendMessage,  // 补全当前数据结构或表达式的这一项。
  onResumeInterrupt,  // 补全当前数据结构或表达式的这一项。
  onStopStreaming,  // 补全当前数据结构或表达式的这一项。
}: ChatViewProps) {  // 补全当前数据结构或表达式的这一项。
  // 按会话读取运行记录。没有会话时复用稳定的空状态。
  const runtime = useChatStore((state) =>  // 从 Hook 取得并跟踪 runtime。
    threadId ? (state.byThread[threadId] ?? EMPTY_THREAD_RUNTIME) : EMPTY_THREAD_RUNTIME,  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  // 人工输入卡片在请求处理中禁用，防止重复提交同一个中断。
  const requestActive = useChatStore((state) => Boolean(threadId && state.controllers[threadId]));  // 从 Hook 取得并跟踪 requestActive。

  const turns = useMemo(() => groupTurns(runtime.messages), [runtime.messages]);
  const navigatorItems = useMemo(() => turns.flatMap<ConversationNavigatorItem>(({ user, replies }) =>
    user ? [{
      id: user.id,
      question: user.content.slice(0, 240),
      answer: replies.find(isAnswer)?.content.slice(0, 480),
      bookmarkable: !user.id.startsWith('local-user-'),
    }] : [],
  ), [turns]);
  const showNavigator = navigatorItems.length > 1;
  const { viewportRef, activeTurnId, onHistoryScroll, navigateToTurn, followLatestReply } =
    useConversationScroll(threadId, runtime);

  function sendMessage(content: string) {
    followLatestReply();
    onSendMessage(content);
  }

  const isStreaming = runtime.status === 'streaming';  // 计算或保存 isStreaming。
  const isInterrupted = runtime.pendingInterrupt !== null;  // 计算或保存 isInterrupted。

  const kbNameMap = new Map(knowledgeBases.map((kb) => [kb.kb_id, kb.name]));  // 计算或保存 kbNameMap。

  return (  // 返回当前状态下的组件内容。
    <section className="flex h-full min-w-0 flex-1 flex-col bg-[#f8fafc]">{/* 组织同一主题的界面区域。 */}
      <header className="flex h-14 shrink-0 items-center justify-between border-b border-slate-200/75 bg-white/80 px-5 backdrop-blur-md">{/* 渲染 header 组件或元素。 */}
        <div className="min-w-0">{/* 用容器组织本组内容和布局。 */}
          <h2 className="truncate text-sm font-semibold tracking-tight text-slate-900">{/* 渲染 h2 组件或元素。 */}
            {threadTitle ?? '新工作区'}{/* 将表达式计算的值放入当前界面区域。 */}
          </h2>{/* 结束 h2 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}

        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          <Button /* 渲染 Button 组件或元素。 */
            size="icon" /* 提供 size 的值或类型约束。 */
            variant={isInspectorOpen ? 'secondary' : 'ghost'} /* 提供 variant 的值或类型约束。 */
            onClick={onToggleInspector} /* 设置在用户点击时触发动作。 */
            title={isInspectorOpen ? '收起调试面板' : '展开调试面板'} /* 记录用于标题或弹窗的简短名称。 */
            className={cn(  // 设置保持组件基础样式并合并局部样式。
              'h-8 w-8 rounded-xl',  // 使用这段固定文本、标签或类名。
              isInspectorOpen ? 'bg-blue-50 text-blue-700 ring-1 ring-blue-200/80' : 'text-slate-500 hover:text-slate-900',  // 补全当前数据结构或表达式的这一项。
            )} /* 结束或衔接当前声明、表达式或组件参数。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <PanelRight className="h-4 w-4" />{/* 渲染 PanelRight 组件或元素。 */}
          </Button>{/* 结束 Button 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </header>{/* 结束 header 对应的界面区域。 */}

      {!threadId ? (  // 补全当前数据结构或表达式的这一项。
        <div className="flex flex-1 flex-col items-center justify-center px-6 text-center">{/* 用容器组织本组内容和布局。 */}
          <div className="animate-fade-up flex max-w-md flex-col items-center">{/* 用容器组织本组内容和布局。 */}
            <div className="mb-5 rounded-3xl bg-blue-50/80 p-2 ring-1 ring-blue-100">
              <BrandLogo size="lg" />
            </div>
            <h3 className="text-xl font-semibold tracking-tight text-slate-950">{/* 渲染 h3 组件或元素。 */}
              今天想一起完成什么？{/* 呈现当前控件的可见文本或子项。 */}
            </h3>{/* 结束 h3 对应的界面区域。 */}
            <p className="mt-2 text-xs leading-relaxed text-slate-500">{/* 呈现说明或提示文本。 */}
              创建会话后，可以在输入框自由切换职责模型并挂载专属知识库。{/* 呈现当前控件的可见文本或子项。 */}
            </p>{/* 结束 p 对应的界面区域。 */}
            <Button variant="brand" onClick={onCreateFirstThread} className="mt-6 h-10 rounded-xl px-5">{/* 渲染 Button 组件或元素。 */}
              <SquarePen className="h-4 w-4" />{/* 渲染 SquarePen 组件或元素。 */}
              开始新会话{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </div>  // 结束 div 对应的界面区域。
      ) : (  // 补全当前数据结构或表达式的这一项。
        <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
          <div className="relative flex min-h-0 flex-1">
            <div
              ref={viewportRef}
              onScroll={onHistoryScroll}
              className={cn('min-w-0 flex-1 overflow-y-auto px-5 pt-6 pb-8', showNavigator && 'pl-11')}
            >
              <div className="mx-auto max-w-3xl">{/* 用容器组织本组内容和布局。 */}
                {runtime.messages.length === 0 && !isStreaming && (  // 补全当前数据结构或表达式的这一项。
                  <div className="animate-fade-up pt-10 pb-6">{/* 用容器组织本组内容和布局。 */}
                    <div className="mb-7 flex flex-col items-center text-center">{/* 用容器组织本组内容和布局。 */}
                      <div className="mb-4 rounded-2xl bg-blue-50/75 p-1.5 ring-1 ring-blue-100">
                        <BrandLogo size="md" />
                      </div>
                      <h3 className="text-xl font-semibold tracking-tight text-slate-950">{/* 渲染 h3 组件或元素。 */}
                        通用智能体助手{/* 呈现当前控件的可见文本或子项。 */}
                      </h3>{/* 结束 h3 对应的界面区域。 */}
                      <p className="mt-1.5 max-w-md text-xs leading-relaxed text-slate-500">{/* 呈现说明或提示文本。 */}
                        支持自动路由编排、按需工具调用、混合知识检索与人工确认介入。{/* 呈现当前控件的可见文本或子项。 */}
                      </p>{/* 结束 p 对应的界面区域。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}

                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">{/* 用容器组织本组内容和布局。 */}
                      {ORCHESTRATOR_PROMPTS.map(({ icon: Icon, label, text }) => (  // 补全当前数据结构或表达式的这一项。
                        <button /* 显示可操作按钮。 */
                          key={text} /* 设置保持列表项在刷新和排序后的身份。 */
                          type="button" /* 设置声明控件语义或载荷类型。 */
                          onClick={() => { if (!isInterrupted) sendMessage(text); }} /* 设置在用户点击时触发动作。 */
                          className="group flex flex-col justify-between rounded-2xl border border-slate-200/85 bg-white p-4 text-left shadow-[0_2px_8px_rgba(15,23,42,0.03)] transition-all duration-150 hover:-translate-y-0.5 hover:border-blue-300/80 hover:shadow-[0_10px_24px_rgba(37,99,235,0.08)] cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                          <div>
                            <span className="mb-2.5 inline-flex items-center gap-1.5 rounded-lg bg-slate-100 px-2 py-1 text-[11px] font-medium text-slate-600 transition-colors group-hover:bg-blue-50 group-hover:text-blue-700">
                              <Icon className="h-3 w-3" />
                              {label}
                            </span>
                            <span className="block text-xs leading-relaxed text-slate-700 group-hover:text-slate-950">{/* 渲染行内文字或图标。 */}
                              {text}{/* 将表达式计算的值放入当前界面区域。 */}
                            </span>{/* 结束 span 对应的界面区域。 */}
                          </div>
                          <span className="mt-3.5 flex items-center justify-end text-slate-300 transition-all group-hover:translate-x-0.5 group-hover:-translate-y-0.5 group-hover:text-blue-600">{/* 渲染行内文字或图标。 */}
                            <ArrowUpRight className="h-3.5 w-3.5" />{/* 渲染 ArrowUpRight 组件或元素。 */}
                          </span>{/* 结束 span 对应的界面区域。 */}
                        </button>  // 结束 button 对应的界面区域。
                      ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    </div>{/* 结束 div 对应的界面区域。 */}
                  </div>  // 结束 div 对应的界面区域。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

                <ConversationHistory key={threadId} runtime={runtime} turns={turns} kbNameMap={kbNameMap} />
              </div>{/* 结束 div 对应的界面区域。 */}
            </div>{/* 结束 div 对应的界面区域。 */}
            {showNavigator && (
              <div className="pointer-events-none absolute inset-y-2 left-1 z-10 flex items-center">
                <ConversationNavigator
                  items={navigatorItems}
                  activeId={navigatorItems.some((item) => item.id === activeTurnId) ? activeTurnId : navigatorItems.at(-1)?.id}
                  onNavigate={navigateToTurn}
                  threadId={threadId}
                  accountId={accountId}
                />
              </div>
            )}
          </div>

          <div className="shrink-0 bg-gradient-to-t from-[#f8fafc] via-[#f8fafc] to-transparent px-5 pt-1 pb-5">{/* 用容器组织本组内容和布局。 */}
            <NodeStatusBar activeNode={runtime.activeTasks.at(-1)?.node ?? null} status={runtime.status} />{/* 渲染 NodeStatusBar 组件或元素。 */}

            <div className="mx-auto max-w-3xl">{/* 用容器组织本组内容和布局。 */}
              <AnimatePresence mode="wait" initial={false}>{/* 渲染 AnimatePresence 组件或元素。 */}
                {runtime.pendingInterrupt && (  // 补全当前数据结构或表达式的这一项。
                  <HitlInterruptRenderer /* 渲染 HitlInterruptRenderer 组件或元素。 */
                    key={runtime.pendingInterrupt.interrupt_id} /* 设置保持列表项在刷新和排序后的身份。 */
                    interrupt={runtime.pendingInterrupt} /* 提供 interrupt 的值或类型约束。 */
                    disabled={requestActive} /* 设置当前是否禁止交互。 */
                    onSubmit={(decision) => {
                      followLatestReply();
                      onResumeInterrupt(runtime.pendingInterrupt!.interrupt_id, decision);
                    }}
                  />  // 结束或衔接当前声明、表达式或组件参数。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </AnimatePresence>{/* 结束 AnimatePresence 对应的界面区域。 */}
              <ChatComposer /* 渲染 ChatComposer 组件或元素。 */
                models={models} /* 提供 models 的值或类型约束。 */
                modelPreferencesPending={modelPreferencesPending}
                attachedEmbeddingModels={attachedEmbeddingModels} /* 提供 attachedEmbeddingModels 的值或类型约束。 */
                embeddingConflict={embeddingConflict} /* 提供 embeddingConflict 的值或类型约束。 */
                knowledgeBases={knowledgeBases} /* 提供 knowledgeBases 的值或类型约束。 */
                attachedKbIds={attachedKbIds} /* 提供 attachedKbIds 的值或类型约束。 */
                onSelectModel={onSelectModel} /* 将 onSelectModel 交给此控件处理交互。 */
                onToggleKnowledgeBase={onToggleKnowledgeBase} /* 将 onToggleKnowledgeBase 交给此控件处理交互。 */
                onOpenKnowledgeWorkspace={onOpenKnowledgeWorkspace} /* 将 onOpenKnowledgeWorkspace 交给此控件处理交互。 */
                onSendMessage={sendMessage}
                onStopStreaming={onStopStreaming} /* 将 onStopStreaming 交给此控件处理交互。 */
                isStreaming={isStreaming} /* 提供 isStreaming 的值或类型约束。 */
                isInterrupted={isInterrupted} /* 提供 isInterrupted 的值或类型约束。 */
                voiceControls={accountId !== undefined && (
                  <VoiceControls
                    key={`${accountId}:${threadId}`}
                    accountId={accountId}
                    threadId={threadId}
                    completedReply={runtime.completedReply}
                    busy={requestActive || isStreaming || isInterrupted}
                    interrupted={isInterrupted}
                    onTranscript={sendMessage}
                  />
                )}
              />{/* 结束或衔接当前声明、表达式或组件参数。 */}
            </div>{/* 结束 div 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </>  // 结束当前 JSX 片段。
      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

    </section>  // 结束 section 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
