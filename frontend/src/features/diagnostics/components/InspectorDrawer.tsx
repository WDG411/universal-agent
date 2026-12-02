// 按需查看事件、token 合并内容和服务端图快照。

import { useId, useState } from 'react';
import * as Tabs from '@radix-ui/react-tabs';  // 借用无障碍控件基元及其交互语义。
import {  // 导入下方列出的共享依赖。
  Activity,  // 补全当前数据结构或表达式的这一项。
  ChevronDown,  // 补全当前数据结构或表达式的这一项。
  ChevronRight,  // 补全当前数据结构或表达式的这一项。
  Database,  // 补全当前数据结构或表达式的这一项。
  RefreshCw,  // 补全当前数据结构或表达式的这一项。
  Trash2,  // 补全当前数据结构或表达式的这一项。
  X,  // 补全当前数据结构或表达式的这一项。
} from 'lucide-react';  // 使用这段固定文本、标签或类名。
import { motion } from 'motion/react';  // 为界面状态转换提供动画。
import type { ThreadStateResponse } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { Badge } from '@/shared/components/ui/Badge';  // 引入 @/shared/components/ui/Badge 提供的能力。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import type { DiagnosticTurn, RecordedSseEvent } from '../eventLog';
import { useInspectorStore } from '../store';  // 引入 ../store 提供的能力。

interface InspectorDrawerProps {  // 定义 InspectorDrawerProps 所使用的字段或可选类型。
  threadId?: string;  // 提供 threadId 的值或类型约束。
  serverState?: ThreadStateResponse;  // 提供 serverState 的值或类型约束。
  isStateLoading: boolean;  // 提供 isStateLoading 的值或类型约束。
  onRefreshState: () => void;  // 将 onRefreshState 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

function eventTone(eventName: RecordedSseEvent['event']['event']) {  // 声明 eventTone 的调用入口及其输入约定。
  if (eventName === 'error') return 'red' as const;  // 仅在当前条件满足时执行后续逻辑。
  if (eventName === 'interrupt') return 'amber' as const;  // 仅在当前条件满足时执行后续逻辑。
  if (eventName === 'tool_call' || eventName === 'tool_result') return 'blue' as const;  // 仅在当前条件满足时执行后续逻辑。
  if (eventName === 'done') return 'green' as const;  // 仅在当前条件满足时执行后续逻辑。
  return 'neutral' as const;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

// 运行中可以展开近期的原始分片，结束后查阅合并文本。
function TokenRow({ item }: { item: RecordedSseEvent }) {  // 声明 TokenRow 的调用入口及其输入约定。
  if (item.event.event !== 'token' || !item.tokenBatch) return null;  // 仅在当前条件满足时执行后续逻辑。
  const { count, fragments } = item.tokenBatch;  // 补全当前数据结构或表达式的这一项。
  const { content, reasoning, message_id } = item.event.data;  // 补全当前数据结构或表达式的这一项。
  return (  // 返回当前状态下的组件内容。
    <details className="group rounded-xl border border-zinc-200/80 bg-zinc-50/50">{/* 渲染 details 组件或元素。 */}
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-2.5 py-2">{/* 渲染 summary 组件或元素。 */}
        <span className="flex items-center gap-1.5">{/* 渲染行内文字或图标。 */}
          <ChevronDown className="h-3 w-3 text-zinc-400 group-open:rotate-180" />{/* 渲染 ChevronDown 组件或元素。 */}
          <Badge className="font-mono text-[10px]">token</Badge>{/* 渲染 Badge 组件或元素。 */}
          <span className="text-zinc-500">{fragments ? `${count} 个分片` : `已合并 ${count} 个分片`}</span>{/* 渲染行内文字或图标。 */}
        </span>{/* 结束 span 对应的界面区域。 */}
        <span className="font-mono text-[10px] text-zinc-400">{item.timestamp}</span>{/* 渲染行内文字或图标。 */}
      </summary>{/* 结束 summary 对应的界面区域。 */}
      <div className="max-h-64 overflow-auto border-t border-zinc-200/70 bg-white px-3 py-2">{/* 用容器组织本组内容和布局。 */}
        <p className="mb-2 break-all font-mono text-[10px] text-zinc-500">{message_id}</p>{/* 呈现说明或提示文本。 */}
        {fragments ? (  // 补全当前数据结构或表达式的这一项。
          <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
            {count > fragments.length && (  // 补全当前数据结构或表达式的这一项。
              <p className="mb-2 text-zinc-500">显示最近 {fragments.length} 个分片</p>  // 呈现说明或提示文本。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <pre className="whitespace-pre-wrap break-all font-mono text-[11px]">{/* 渲染 pre 组件或元素。 */}
              {JSON.stringify(fragments, null, 2)}{/* 将表达式计算的值放入当前界面区域。 */}
            </pre>{/* 结束 pre 对应的界面区域。 */}
          </>  // 结束当前 JSX 片段。
        ) : (  // 补全当前数据结构或表达式的这一项。
          <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
            {reasoning && <pre className="mb-2 whitespace-pre-wrap break-all text-zinc-500">{reasoning}</pre>}{/* 仅在相应状态成立时显示这部分内容。 */}
            {content && <pre className="whitespace-pre-wrap break-all text-zinc-900">{content}</pre>}{/* 仅在相应状态成立时显示这部分内容。 */}
          </>  // 结束当前 JSX 片段。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
    </details>  // 结束 details 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

function EventRow({ item }: { item: RecordedSseEvent }) {  // 声明 EventRow 的调用入口及其输入约定。
  const [expanded, setExpanded] = useState(  // 从 Hook 取得并跟踪 expanded。
    item.event.event === 'interrupt' ||  // 补全当前数据结构或表达式的这一项。
      item.event.event === 'tool_call' ||  // 补全当前数据结构或表达式的这一项。
      item.event.event === 'tool_result' ||  // 补全当前数据结构或表达式的这一项。
      item.event.event === 'error',  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <div className="overflow-hidden rounded-xl border border-zinc-200/80 bg-zinc-50/50">{/* 用容器组织本组内容和布局。 */}
      <button /* 显示可操作按钮。 */
        type="button" /* 设置声明控件语义或载荷类型。 */
        onClick={() => setExpanded((prev) => !prev)} /* 设置在用户点击时触发动作。 */
        className="flex w-full items-center justify-between px-2.5 py-2 text-left transition-colors hover:bg-zinc-100/80 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <div className="flex items-center gap-1.5">{/* 用容器组织本组内容和布局。 */}
          {expanded ? (  // 补全当前数据结构或表达式的这一项。
            <ChevronDown className="h-3 w-3 text-zinc-400" />  // 渲染 ChevronDown 组件或元素。
          ) : (  // 补全当前数据结构或表达式的这一项。
            <ChevronRight className="h-3 w-3 text-zinc-400" />  // 渲染 ChevronRight 组件或元素。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <Badge tone={eventTone(item.event.event)} className="font-mono text-[10px]">{/* 渲染 Badge 组件或元素。 */}
            {item.event.event}{/* 将表达式计算的值放入当前界面区域。 */}
          </Badge>{/* 结束 Badge 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        <span className="font-mono text-[10px] text-zinc-400">{item.timestamp}</span>{/* 渲染行内文字或图标。 */}
      </button>{/* 结束 button 对应的界面区域。 */}

      {expanded && (  // 补全当前数据结构或表达式的这一项。
        <pre className="overflow-x-auto border-t border-zinc-200/70 bg-white px-3 py-2 font-mono text-[11px] leading-relaxed whitespace-pre-wrap break-all text-zinc-700">{/* 渲染 pre 组件或元素。 */}
          {JSON.stringify(item.event.data, null, 2)}{/* 将表达式计算的值放入当前界面区域。 */}
        </pre>  // 结束 pre 对应的界面区域。
      )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

function TurnEventGroup({ turn, defaultExpanded }: { turn: DiagnosticTurn; defaultExpanded: boolean }) {
  const [userExpanded, setUserExpanded] = useState<boolean>();
  const expanded = userExpanded ?? defaultExpanded;
  const rowsId = useId();

  return (
    <section className="rounded-xl border border-zinc-200 bg-white">
      <h3 className={expanded ? 'sticky top-0 z-10' : undefined}>
        <button
          type="button"
          aria-expanded={expanded}
          aria-controls={rowsId}
          onClick={() => setUserExpanded(!expanded)}
          className="group flex w-full cursor-pointer items-center gap-2 rounded-xl border-zinc-200 bg-zinc-50 px-3 py-2.5 text-left text-[13px] leading-5 font-medium text-zinc-900 hover:bg-zinc-100 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-blue-500 aria-expanded:rounded-b-none aria-expanded:border-b"
        >
          <ChevronRight
            aria-hidden="true"
            className="size-4 shrink-0 text-zinc-500 transition-transform group-aria-expanded:rotate-90 motion-reduce:transition-none"
          />
          <span className="line-clamp-2 min-w-0 [overflow-wrap:anywhere]">{turn.title}</span>
        </button>
      </h3>
      <div id={rowsId} hidden={!expanded} className="space-y-1.5 p-2">
        {expanded && turn.rows.map((item) => item.event.event === 'token'
          ? <TokenRow key={item.id} item={item} />
          : <EventRow key={item.id} item={item} />)}
      </div>
    </section>
  );
}

export function InspectorDrawer({  // 声明 InspectorDrawer 的调用入口及其输入约定。
  threadId,  // 补全当前数据结构或表达式的这一项。
  serverState,  // 补全当前数据结构或表达式的这一项。
  isStateLoading,  // 补全当前数据结构或表达式的这一项。
  onRefreshState,  // 补全当前数据结构或表达式的这一项。
}: InspectorDrawerProps) {  // 补全当前数据结构或表达式的这一项。
  const [tab, setTab] = useState<'events' | 'state'>('events');  // 从 Hook 取得并跟踪 tab。
  const isOpen = useInspectorStore((s) => s.isOpen);  // 从 Hook 取得并跟踪 isOpen。
  const toggleOpen = useInspectorStore((s) => s.toggleOpen);  // 从 Hook 取得并跟踪 toggleOpen。
  const turns = useInspectorStore((state) => threadId ? state.turnsByThread[threadId] : undefined);
  const liveState = useInspectorStore((state) => threadId ? state.liveStateByThread[threadId] : undefined);
  const clearThreadEvents = useInspectorStore((s) => s.clearThreadEvents);  // 从 Hook 取得并跟踪 clearThreadEvents。

  if (!isOpen) {  // 仅在当前条件满足时执行后续逻辑。
    return null;  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。

  // 优先使用主动加载的后端快照，缺少时回退到随 SSE 更新的图状态。
  const displayState = serverState ?? liveState;  // 计算或保存 displayState。

  return (  // 返回当前状态下的组件内容。
    <motion.aside /* 渲染 motion.aside 组件或元素。 */
      initial={{ opacity: 0, x: 18 }} /* 提供 initial 的值或类型约束。 */
      animate={{ opacity: 1, x: 0 }} /* 提供 animate 的值或类型约束。 */
      transition={{ duration: 0.18 }} /* 提供 transition 的值或类型约束。 */
      className="flex h-full w-[380px] shrink-0 flex-col border-l border-zinc-200/80 bg-white" /* 设置保持组件基础样式并合并局部样式。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      <div className="flex h-13 items-center justify-between border-b border-zinc-200/70 px-4">{/* 用容器组织本组内容和布局。 */}
        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          <span className="text-xs font-semibold tracking-tight text-zinc-900">调试检查器</span>{/* 渲染行内文字或图标。 */}
          {threadId && (  // 补全当前数据结构或表达式的这一项。
            <span className="rounded-md bg-zinc-100 px-1.5 py-0.5 font-mono text-[10px] text-zinc-500">{/* 渲染行内文字或图标。 */}
              {threadId.slice(0, 8)}{/* 将表达式计算的值放入当前界面区域。 */}
            </span>  // 结束 span 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        <Button size="icon" variant="ghost" onClick={toggleOpen} title="收起调试面板" className="h-7 w-7">{/* 渲染 Button 组件或元素。 */}
          <X className="h-3.5 w-3.5" />{/* 渲染 X 组件或元素。 */}
        </Button>{/* 结束 Button 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      <Tabs.Root /* 渲染 Tabs.Root 组件或元素。 */
        value={tab} /* 设置控件的当前值。 */
        onValueChange={(value) => setTab(value as 'events' | 'state')} /* 将 onValueChange 交给此控件处理交互。 */
        className="flex min-h-0 flex-1 flex-col" /* 设置保持组件基础样式并合并局部样式。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <div className="flex items-center justify-between border-b border-zinc-100 px-3.5 py-2">{/* 用容器组织本组内容和布局。 */}
          <Tabs.List className="flex items-center gap-0.5 rounded-xl bg-zinc-100 p-0.5 text-xs">{/* 渲染 Tabs.List 组件或元素。 */}
            <Tabs.Trigger /* 渲染 Tabs.Trigger 组件或元素。 */
              value="events" /* 设置控件的当前值。 */
              className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-zinc-500 transition-all hover:text-zinc-800 data-[state=active]:bg-white data-[state=active]:font-medium data-[state=active]:text-zinc-950 data-[state=active]:shadow-2xs cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <Activity className="h-3.5 w-3.5" />{/* 渲染 Activity 组件或元素。 */}
              <span>SSE</span>
            </Tabs.Trigger>{/* 结束 Tabs.Trigger 对应的界面区域。 */}
            <Tabs.Trigger /* 渲染 Tabs.Trigger 组件或元素。 */
              value="state" /* 设置控件的当前值。 */
              className="flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-zinc-500 transition-all hover:text-zinc-800 data-[state=active]:bg-white data-[state=active]:font-medium data-[state=active]:text-zinc-950 data-[state=active]:shadow-2xs cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <Database className="h-3.5 w-3.5" />{/* 渲染 Database 组件或元素。 */}
              <span>Graph State</span>{/* 渲染行内文字或图标。 */}
            </Tabs.Trigger>{/* 结束 Tabs.Trigger 对应的界面区域。 */}
          </Tabs.List>{/* 结束 Tabs.List 对应的界面区域。 */}

          {tab === 'events' && threadId && (  // 补全当前数据结构或表达式的这一项。
            <Button /* 渲染 Button 组件或元素。 */
              size="icon" /* 提供 size 的值或类型约束。 */
              variant="ghost" /* 提供 variant 的值或类型约束。 */
              onClick={() => clearThreadEvents(threadId)} /* 设置在用户点击时触发动作。 */
              title="清空事件记录" /* 设置用于标题或弹窗的简短名称。 */
              className="h-7 w-7 text-zinc-400 hover:text-zinc-700" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <Trash2 className="h-3.5 w-3.5" />{/* 渲染 Trash2 组件或元素。 */}
            </Button>  // 结束 Button 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

          {tab === 'state' && threadId && (  // 补全当前数据结构或表达式的这一项。
            <Button /* 渲染 Button 组件或元素。 */
              size="icon" /* 提供 size 的值或类型约束。 */
              variant="ghost" /* 提供 variant 的值或类型约束。 */
              onClick={onRefreshState} /* 设置在用户点击时触发动作。 */
              disabled={isStateLoading} /* 设置当前是否禁止交互。 */
              title="刷新后端快照" /* 设置用于标题或弹窗的简短名称。 */
              className="h-7 w-7 text-zinc-500 hover:text-zinc-900" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <RefreshCw className={`h-3.5 w-3.5 ${isStateLoading ? 'animate-spin' : ''}`} />{/* 渲染 RefreshCw 组件或元素。 */}
            </Button>  // 结束 Button 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </div>{/* 结束 div 对应的界面区域。 */}

        <Tabs.Content value="events" className="flex-1 overflow-y-auto p-3.5 text-xs outline-none">{/* 渲染 Tabs.Content 组件或元素。 */}
          {!threadId ? (  // 补全当前数据结构或表达式的这一项。
            <div className="py-10 text-center text-zinc-400">选择或新建会话后查看实时运行数据</div>  // 用容器组织本组内容和布局。
          ) : !turns?.length ? (
            <div className="py-10 text-center text-zinc-400">暂无 SSE 事件流</div>  // 用容器组织本组内容和布局。
          ) : (  // 补全当前数据结构或表达式的这一项。
            <div key={threadId} className="space-y-2">
              {turns.map((turn, index) => (
                <TurnEventGroup key={turn.id} turn={turn} defaultExpanded={index === turns.length - 1} />
              ))}
            </div>
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </Tabs.Content>{/* 结束 Tabs.Content 对应的界面区域。 */}

        <Tabs.Content value="state" className="flex-1 overflow-y-auto p-3.5 text-xs outline-none">{/* 渲染 Tabs.Content 组件或元素。 */}
          {!threadId ? (  // 补全当前数据结构或表达式的这一项。
            <div className="py-10 text-center text-zinc-400">选择或新建会话后查看实时运行数据</div>  // 用容器组织本组内容和布局。
          ) : displayState ? (  // 补全当前数据结构或表达式的这一项。
            <div className="space-y-3">{/* 用容器组织本组内容和布局。 */}
              <div className="flex flex-wrap items-center gap-1.5">{/* 用容器组织本组内容和布局。 */}
                <span className="text-[11px] font-medium text-zinc-500">next_nodes</span>{/* 渲染行内文字或图标。 */}
                {displayState.next_nodes.length === 0 ? (  // 补全当前数据结构或表达式的这一项。
                  <Badge>END</Badge>  // 渲染 Badge 组件或元素。
                ) : (  // 补全当前数据结构或表达式的这一项。
                  displayState.next_nodes.map((node) => (  // 执行 displayState.next_nodes.map，更新或消费当前数据。
                    <Badge key={node} tone="amber">{/* 渲染 Badge 组件或元素。 */}
                      {node}{/* 将表达式计算的值放入当前界面区域。 */}
                    </Badge>  // 结束 Badge 对应的界面区域。
                  ))  // 结束或衔接当前声明、表达式或组件参数。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
              <pre className="overflow-x-auto rounded-xl border border-zinc-200 bg-zinc-900 p-3 font-mono text-[11px] leading-relaxed text-zinc-100">{/* 渲染 pre 组件或元素。 */}
                {JSON.stringify(displayState, null, 2)}{/* 将表达式计算的值放入当前界面区域。 */}
              </pre>{/* 结束 pre 对应的界面区域。 */}
            </div>  // 结束 div 对应的界面区域。
          ) : (  // 补全当前数据结构或表达式的这一项。
            <div className="py-10 text-center text-zinc-400">当前会话尚无持久化 State</div>  // 用容器组织本组内容和布局。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </Tabs.Content>{/* 结束 Tabs.Content 对应的界面区域。 */}
      </Tabs.Root>{/* 结束 Tabs.Root 对应的界面区域。 */}
    </motion.aside>  // 结束 motion.aside 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
