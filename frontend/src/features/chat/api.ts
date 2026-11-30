import { useQuery } from '@tanstack/react-query';
import type { AgentMetaItem } from '@/protocol/api';
import { httpGet } from '@/shared/api/http';

export const metaQueryKeys = {
  agents: ['meta', 'agents'] as const,
};

export function useAgentList() {
  return useQuery({
    queryKey: metaQueryKeys.agents,
    queryFn: () => httpGet<AgentMetaItem[]>('/meta/agents'),
  });
}
