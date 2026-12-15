// 呈现工具调用、等待、结果和异常，并提供相关引用的预览入口。

import { ArrowUpRight, Check, ChevronDown, CircleAlert, FileText, Wrench } from 'lucide-react';
import type { ToolCallItem } from '@/protocol/api';
import type { KnowledgeSource } from '@/protocol/events';

const TOOL_LABELS: Record<string, string> = {
  ask_human: '向你确认',
  search_knowledge_base: '查阅知识库',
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
  const detail = !call.is_error && isHumanInput ? call.output : null;
  const Icon = call.is_error ? CircleAlert : finished ? Check : Wrench;

  const summary = (
    <>
      <Icon
        aria-hidden="true"
        className={
          call.is_error
            ? 'h-3.5 w-3.5 shrink-0 text-error'
            : finished
              ? 'h-3.5 w-3.5 shrink-0 text-success'
              : 'h-3.5 w-3.5 shrink-0 text-on-surface-variant'
        }
      />
      <span className="shrink-0 font-medium text-on-surface">{TOOL_LABELS[call.name] ?? '使用工具'}</span>
      {question && <span className="truncate text-on-surface-variant">{question}</span>}
      <span className="ml-auto shrink-0 text-on-surface-variant">{status}</span>
    </>
  );
  const cardClass = 'text-xs text-on-surface-variant';
  const summaryClass = 'flex items-center gap-2 py-1';
  if (!sourceCount && !detail && !question) {
    return <div className={cardClass}><div className={summaryClass}>{summary}</div></div>;
  }
  return (
    <details className={`group/tool ${cardClass}`}>
      <summary className={`${summaryClass} cursor-pointer list-none rounded`}>
        {summary}
        <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 shrink-0 transition-transform group-open/tool:rotate-180" />
      </summary>
      <div className="ml-5 space-y-2 border-l border-outline-variant py-1.5 pl-3">
        {question && <p className="whitespace-pre-wrap break-words text-on-surface">{question}</p>}
        {detail && <p className="whitespace-pre-wrap break-words text-on-surface-variant">{detail}</p>}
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
                      className="group flex w-full cursor-pointer items-center gap-2 rounded-xl border border-outline-variant bg-surface-container-lowest px-2.5 py-1.5 text-left transition-colors hover:border-primary/45 hover:bg-primary/6 dark:bg-surface-container-low"
                    >
                      <FileText aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-on-surface-variant group-hover:text-primary" />
                      <div className="min-w-0 flex-1">
                        <div className="truncate font-medium text-on-surface">{source.file_name}</div>
                        {section && (
                          <div className="truncate text-[11px] text-on-surface-variant">{section}</div>
                        )}
                      </div>
                      <ArrowUpRight
                        aria-hidden="true"
                        className="h-3.5 w-3.5 shrink-0 text-on-surface-variant/60 transition-colors group-hover:text-primary"
                      />
                    </button>
                  </li>
                );
              }
              return (
                <li key={source.parent_id} className="break-words">
                  <details>
                    <summary className="cursor-pointer py-0.5 text-on-surface">
                      {source.file_name}{section && ` · ${section}`}
                    </summary>
                    <p className="max-h-48 overflow-auto whitespace-pre-wrap border-l border-outline-variant pl-3">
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
