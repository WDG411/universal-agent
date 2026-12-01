// 呈现工具调用、等待、结果和异常，并提供相关引用的预览入口。

import { ArrowUpRight, Check, ChevronDown, CircleAlert, FileText, Wrench } from 'lucide-react';
import type { ToolCallItem } from '@/protocol/api';
import type { KnowledgeSource } from '@/protocol/events';

const TOOL_LABELS: Record<string, string> = {
  ask_human: '向你确认',
  search_knowledge_base: '查阅知识库',
  get_current_time: '查询当前时间',
  add_numbers: '计算数值',
};

interface ToolCallCardProps {
  call: ToolCallItem;
  running: boolean;
  waiting: boolean;
  onInspectSource?: (source: KnowledgeSource) => void;
}

export function ToolCallCard({ call, running, waiting, onInspectSource }: ToolCallCardProps) {
  const isHumanInput = call.name === 'ask_human';
  const isKnowledgeSearch = call.name === 'search_knowledge_base';
  const finished = call.output != null;
  const sourceCount = call.sources?.length ?? 0;
  const status = call.is_error ? '执行失败'
    : finished ? isHumanInput ? '已收到回复'
      : isKnowledgeSearch ? sourceCount ? `找到 ${sourceCount} 个片段` : '未找到匹配片段'
        : '已完成'
      : waiting ? '等待回复' : running ? '执行中' : '未完成';
  const question = isHumanInput && typeof call.args.question === 'string' ? call.args.question : null;
  const detail = !call.is_error && (isHumanInput || call.name === 'add_numbers') ? call.output : null;
  const Icon = call.is_error ? CircleAlert : finished ? Check : Wrench;

  const summary = (
    <>
      <Icon aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-zinc-500" />
      <span className="shrink-0 font-medium text-zinc-900">{TOOL_LABELS[call.name] ?? '使用工具'}</span>
      {question && <span className="truncate text-zinc-500">{question}</span>}
      <span className="ml-auto shrink-0 text-zinc-500">{status}</span>
    </>
  );
  const cardClass = 'text-xs text-zinc-600';
  const summaryClass = 'flex items-center gap-2 py-1';
  if (!sourceCount && !detail && !question) {
    return <div className={cardClass}><div className={summaryClass}>{summary}</div></div>;
  }
  return (
    <details className={`group/tool ${cardClass}`}>
      <summary className={`${summaryClass} cursor-pointer list-none rounded`}>
        {summary}
        <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 shrink-0 group-open/tool:rotate-180" />
      </summary>
      <div className="ml-5 space-y-2 border-l border-zinc-200 py-1.5 pl-3">
        {question && <p className="whitespace-pre-wrap break-words">{question}</p>}
        {detail && <p className="whitespace-pre-wrap break-words text-zinc-600">{detail}</p>}
        {Boolean(sourceCount) && (
          <ul className="space-y-1">
            {call.sources?.map((source) => {
              const section = source.section_path.join(' › ');
              if (onInspectSource) {
                return (
                  <li key={source.parent_id}>
                    <button
                      type="button"
                      onClick={() => onInspectSource(source)}
                      className="group flex w-full items-center gap-2 rounded-lg border border-zinc-200/70 bg-white px-2.5 py-1.5 text-left transition-colors hover:border-indigo-300 hover:bg-indigo-50/30 cursor-pointer"
                    >
                      <FileText aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-zinc-400 group-hover:text-indigo-500" />
                      <div className="min-w-0 flex-1">
                        <div className="truncate font-medium text-zinc-800">{source.file_name}</div>
                        {section && (
                          <div className="truncate text-[11px] text-zinc-500">{section}</div>
                        )}
                      </div>
                      <ArrowUpRight
                        aria-hidden="true"
                        className="h-3.5 w-3.5 shrink-0 text-zinc-300 transition-colors group-hover:text-indigo-600"
                      />
                    </button>
                  </li>
                );
              }
              return (
                <li key={source.parent_id} className="break-words">
                  <details>
                    <summary className="cursor-pointer py-0.5 text-zinc-700">
                      {source.file_name}{section && ` · ${section}`}
                    </summary>
                    <p className="max-h-48 overflow-auto whitespace-pre-wrap border-l border-zinc-200 pl-3">
                      {source.content}
                    </p>
                  </details>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </details>
  );
}
