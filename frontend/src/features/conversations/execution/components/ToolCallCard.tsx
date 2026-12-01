// 呈现工具调用、等待、结果和异常，并提供相关引用的预览入口。

import { ArrowUpRight, Check, ChevronDown, CircleAlert, FileText, Wrench } from 'lucide-react';  // 使用轻量图标表达操作。
import type { ToolCallItem } from '@/protocol/api';  // 复用前后端互通的数据契约。
import type { KnowledgeSource } from '@/protocol/events';  // 复用前后端互通的数据契约。

const TOOL_LABELS: Record<string, string> = {  // 计算或保存 TOOL_LABELS。
  ask_human: '向你确认',  // 提供 ask_human 的值或类型约束。
  search_knowledge_base: '查阅知识库',  // 提供 search_knowledge_base 的值或类型约束。
  get_current_time: '查询当前时间',  // 提供 get_current_time 的值或类型约束。
  add_numbers: '计算数值',  // 提供 add_numbers 的值或类型约束。
};  // 结束或衔接当前声明、表达式或组件参数。

interface ToolCallCardProps {  // 定义 ToolCallCardProps 所使用的字段或可选类型。
  call: ToolCallItem;  // 提供 call 的值或类型约束。
  running: boolean;  // 提供 running 的值或类型约束。
  waiting: boolean;  // 提供 waiting 的值或类型约束。
  onInspectSource?: (source: KnowledgeSource) => void;  // 将 onInspectSource 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

export function ToolCallCard({ call, running, waiting, onInspectSource }: ToolCallCardProps) {  // 声明 ToolCallCard 的调用入口及其输入约定。
  const isHumanInput = call.name === 'ask_human';  // 计算或保存 isHumanInput。
  const isKnowledgeSearch = call.name === 'search_knowledge_base';  // 计算或保存 isKnowledgeSearch。
  const finished = call.output != null;  // 计算或保存 finished。
  const sourceCount = call.sources?.length ?? 0;  // 计算或保存 sourceCount。
  const status = call.is_error ? '执行失败'  // 计算或保存当前执行或资源状态。
    : finished ? isHumanInput ? '已收到回复'  // 补全当前数据结构或表达式的这一项。
      : isKnowledgeSearch ? sourceCount ? `找到 ${sourceCount} 个片段` : '未找到匹配片段'  // 补全当前数据结构或表达式的这一项。
        : '已完成'  // 补全当前数据结构或表达式的这一项。
      : waiting ? '等待回复' : running ? '执行中' : '未完成';  // 补全当前数据结构或表达式的这一项。
  const question = isHumanInput && typeof call.args.question === 'string' ? call.args.question : null;  // 计算或保存 question。
  const detail = !call.is_error && (isHumanInput || call.name === 'add_numbers') ? call.output : null;  // 计算或保存 detail。
  const Icon = call.is_error ? CircleAlert : finished ? Check : Wrench;  // 计算或保存 Icon。

  const summary = (  // 计算或保存 summary。
    <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
      <Icon aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-zinc-500" />{/* 渲染 Icon 组件或元素。 */}
      <span className="shrink-0 font-medium text-zinc-900">{TOOL_LABELS[call.name] ?? '使用工具'}</span>{/* 渲染行内文字或图标。 */}
      {question && <span className="truncate text-zinc-500">{question}</span>}{/* 仅在相应状态成立时显示这部分内容。 */}
      <span className="ml-auto shrink-0 text-zinc-500">{status}</span>{/* 渲染行内文字或图标。 */}
    </>  // 结束当前 JSX 片段。
  );  // 结束或衔接当前声明、表达式或组件参数。
  const cardClass = 'text-xs text-zinc-600';  // 计算或保存 cardClass。
  const summaryClass = 'flex items-center gap-2 py-1';  // 计算或保存 summaryClass。
  if (!sourceCount && !detail && !question) {  // 仅在当前条件满足时执行后续逻辑。
    return <div className={cardClass}><div className={summaryClass}>{summary}</div></div>;  // 以当前分支的结果结束本步骤。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return (  // 返回当前状态下的组件内容。
    <details className={`group/tool ${cardClass}`}>{/* 渲染 details 组件或元素。 */}
      <summary className={`${summaryClass} cursor-pointer list-none rounded`}>{/* 渲染 summary 组件或元素。 */}
        {summary}{/* 将表达式计算的值放入当前界面区域。 */}
        <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 shrink-0 group-open/tool:rotate-180" />{/* 渲染 ChevronDown 组件或元素。 */}
      </summary>{/* 结束 summary 对应的界面区域。 */}
      <div className="ml-5 space-y-2 border-l border-zinc-200 py-1.5 pl-3">{/* 用容器组织本组内容和布局。 */}
        {question && <p className="whitespace-pre-wrap break-words">{question}</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
        {detail && <p className="whitespace-pre-wrap break-words text-zinc-600">{detail}</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
        {Boolean(sourceCount) && (  // 补全当前数据结构或表达式的这一项。
          <ul className="space-y-1">{/* 渲染 ul 组件或元素。 */}
            {call.sources?.map((source) => {  // 补全当前数据结构或表达式的这一项。
              const section = source.section_path.join(' › ');  // 计算或保存 section。
              if (onInspectSource) {  // 仅在当前条件满足时执行后续逻辑。
                return (  // 返回当前状态下的组件内容。
                  <li key={source.parent_id}>{/* 渲染 li 组件或元素。 */}
                    <button /* 显示可操作按钮。 */
                      type="button" /* 设置声明控件语义或载荷类型。 */
                      onClick={() => onInspectSource(source)} /* 设置在用户点击时触发动作。 */
                      className="group flex w-full items-center gap-2 rounded-lg border border-zinc-200/70 bg-white px-2.5 py-1.5 text-left transition-colors hover:border-indigo-300 hover:bg-indigo-50/30 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      <FileText aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-zinc-400 group-hover:text-indigo-500" />{/* 渲染 FileText 组件或元素。 */}
                      <div className="min-w-0 flex-1">{/* 用容器组织本组内容和布局。 */}
                        <div className="truncate font-medium text-zinc-800">{source.file_name}</div>{/* 用容器组织本组内容和布局。 */}
                        {section && (  // 补全当前数据结构或表达式的这一项。
                          <div className="truncate text-[11px] text-zinc-500">{section}</div>  // 用容器组织本组内容和布局。
                        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                      </div>{/* 结束 div 对应的界面区域。 */}
                      <ArrowUpRight /* 渲染 ArrowUpRight 组件或元素。 */
                        aria-hidden="true" /* 提供 aria-hidden 的值或类型约束。 */
                        className="h-3.5 w-3.5 shrink-0 text-zinc-300 transition-colors group-hover:text-indigo-600" /* 记录保持组件基础样式并合并局部样式。 */
                      />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    </button>{/* 结束 button 对应的界面区域。 */}
                  </li>  // 结束 li 对应的界面区域。
                );  // 结束或衔接当前声明、表达式或组件参数。
              }  // 结束或衔接当前声明、表达式或组件参数。
              return (  // 返回当前状态下的组件内容。
                <li key={source.parent_id} className="break-words">{/* 渲染 li 组件或元素。 */}
                  <details>{/* 渲染 details 组件或元素。 */}
                    <summary className="cursor-pointer py-0.5 text-zinc-700">{/* 渲染 summary 组件或元素。 */}
                      {source.file_name}{section && ` · ${section}`}{/* 仅在相应状态成立时显示这部分内容。 */}
                    </summary>{/* 结束 summary 对应的界面区域。 */}
                    <p className="max-h-48 overflow-auto whitespace-pre-wrap border-l border-zinc-200 pl-3">{/* 呈现说明或提示文本。 */}
                      {source.content}{/* 将表达式计算的值放入当前界面区域。 */}
                    </p>{/* 结束 p 对应的界面区域。 */}
                  </details>{/* 结束 details 对应的界面区域。 */}
                </li>  // 结束 li 对应的界面区域。
              );  // 结束或衔接当前声明、表达式或组件参数。
            })}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </ul>  // 结束 ul 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
    </details>  // 结束 details 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
