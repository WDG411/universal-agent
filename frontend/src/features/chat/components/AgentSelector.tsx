import { useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { BookOpen, Check, ChevronDown, GitBranch, RefreshCw, Wrench } from 'lucide-react';
import { motion } from 'motion/react';
import type { AgentMetaItem } from '@/protocol/api';
import { Badge } from '@/shared/components/ui/Badge';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';

interface AgentSelectorProps {
  agents: AgentMetaItem[];
  selectedAgentId: string;
  isLoading?: boolean;
  isError?: boolean;
  inProgress: boolean;
  onChange: (agentId: string) => void;
  onRetry?: () => void;
}

function AgentIcon({ agent }: { agent?: AgentMetaItem }) {
  if (!agent || agent.tier === 'orchestrator') {
    return <GitBranch className="h-3.5 w-3.5 text-indigo-600" />;
  }
  if (agent.agent_id === 'knowledge_agent') {
    return <BookOpen className="h-3.5 w-3.5 text-emerald-600" />;
  }
  return <Wrench className="h-3.5 w-3.5 text-zinc-700" />;
}

export function AgentSelector({
  agents = [],
  selectedAgentId,
  isLoading,
  isError,
  inProgress,
  onChange,
  onRetry,
}: AgentSelectorProps) {
  const [open, setOpen] = useState(false);

  if (isError && agents.length === 0) {
    return (
      <div className="flex items-center gap-1.5">
        <Badge tone="red">Agent 加载失败</Badge>
        {onRetry && (
          <Button size="icon" variant="outline" onClick={onRetry} title="重试加载 Agent 列表">
            <RefreshCw className="h-3.5 w-3.5" />
          </Button>
        )}
      </div>
    );
  }

  const current = agents.find((item) => item.agent_id === selectedAgentId);
  const orchestrators = agents.filter((a) => a.tier === 'orchestrator');
  const specialists = agents.filter((a) => a.tier !== 'orchestrator');
  const isDisabled = Boolean(isLoading || agents.length === 0);

  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger asChild>
        <button
          type="button"
          disabled={isDisabled}
          aria-label="选择下一条消息的智能体"
          title="用于下一条消息"
          className={cn(
            'flex h-8 items-center gap-2 rounded-xl border border-zinc-200/90 bg-white px-2.5 text-xs font-medium text-zinc-800 shadow-2xs transition-all cursor-pointer',
            'hover:border-zinc-300 hover:bg-zinc-50 disabled:cursor-not-allowed disabled:opacity-55',
            open && 'border-zinc-400 ring-2 ring-zinc-900/5',
          )}
        >
          <AgentIcon agent={current} />
          <span>{current?.name ?? (isLoading ? '加载中...' : '选择 Agent')}</span>
          <ChevronDown
            className={cn(
              'h-3.5 w-3.5 text-zinc-400 transition-transform duration-150',
              open && 'rotate-180',
            )}
          />
        </button>
      </Popover.Trigger>

      <Popover.Portal>
        <Popover.Content side="top" align="end" sideOffset={8} className="z-50 outline-none">
          <motion.div
            initial={{ opacity: 0, y: -4, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            transition={{ duration: 0.14 }}
            className="w-80 overflow-hidden rounded-2xl border border-zinc-200/90 bg-white p-1.5 shadow-[0_12px_36px_rgba(0,0,0,0.09)]"
          >
            {inProgress && <p className="px-2.5 py-1.5 text-xs text-zinc-500">用于下一条消息</p>}
            {orchestrators.length > 0 && (
              <div className="mb-1">
                <div className="px-2.5 py-1.5 text-[11px] font-medium text-zinc-400">
                  自动选择工作方式
                </div>
                {orchestrators.map((agent) => {
                  const selected = agent.agent_id === selectedAgentId;
                  return (
                    <button
                      key={agent.agent_id}
                      type="button"
                      onClick={() => {
                        onChange(agent.agent_id);
                        setOpen(false);
                      }}
                      className={cn(
                        'flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors cursor-pointer',
                        selected ? 'bg-zinc-100/90' : 'hover:bg-zinc-50',
                      )}
                    >
                      <div className="mt-0.5">
                        <AgentIcon agent={agent} />
                      </div>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5">
                          <span className="text-xs font-semibold text-zinc-900">{agent.name}</span>
                        </div>
                        <p className="mt-0.5 line-clamp-2 text-[11px] leading-relaxed text-zinc-500">
                          {agent.description}
                        </p>
                      </div>
                      <div className="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center">
                        {selected && <Check className="h-3.5 w-3.5 text-zinc-900" />}
                      </div>
                    </button>
                  );
                })}
              </div>
            )}

            {specialists.length > 0 && (
              <div className="border-t border-zinc-100 pt-1">
                <div className="px-2.5 py-1.5 text-[11px] font-medium text-zinc-400">
                  指定工作方式
                </div>
                <div className="space-y-0.5">
                  {specialists.map((agent) => {
                    const selected = agent.agent_id === selectedAgentId;
                    return (
                      <button
                        key={agent.agent_id}
                        type="button"
                        onClick={() => {
                          onChange(agent.agent_id);
                          setOpen(false);
                        }}
                        className={cn(
                          'flex w-full items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors cursor-pointer',
                          selected ? 'bg-zinc-100/90' : 'hover:bg-zinc-50',
                        )}
                      >
                        <div className="mt-0.5">
                          <AgentIcon agent={agent} />
                        </div>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="text-xs font-semibold text-zinc-900">{agent.name}</span>
                          </div>
                          <p className="mt-0.5 line-clamp-2 text-[11px] leading-relaxed text-zinc-500">
                            {agent.description}
                          </p>
                        </div>
                        <div className="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center">
                          {selected && <Check className="h-3.5 w-3.5 text-zinc-900" />}
                        </div>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </motion.div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
