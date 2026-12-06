// 按知识库维度串行排队合并检索配置补丁，防止高频连续切换造成请求乱序覆盖。

import { useCallback, useRef } from 'react';
import { toast } from 'sonner';
import type { KnowledgeBaseItem } from '@/protocol/api';
import { ApiError } from '@/shared/api/http';

type UpdateConfigFn = (payload: {
  kb_id: string;
  config: KnowledgeBaseItem['config'];
}) => Promise<KnowledgeBaseItem>;

export function useQueuedKnowledgeConfig(
  activeKb: KnowledgeBaseItem | undefined,
  updateConfig: UpdateConfigFn,
) {
  const latestConfigDraftRef = useRef<Record<string, KnowledgeBaseItem['config']>>({});
  const configQueueRef = useRef<Record<string, Promise<void>>>({});

  return useCallback(
    (patch: Partial<KnowledgeBaseItem['config']>) => {
      if (!activeKb) return;
      const kbId = activeKb.kb_id;
      const baseConfig = latestConfigDraftRef.current[kbId] ?? activeKb.config;
      const mergedConfig = { ...baseConfig, ...patch };
      latestConfigDraftRef.current[kbId] = mergedConfig;

      const prev = configQueueRef.current[kbId] ?? Promise.resolve();
      const next = prev
        .catch(() => undefined)
        .then(async () => {
          const updated = await updateConfig({
            kb_id: kbId,
            config: mergedConfig,
          });
          if (latestConfigDraftRef.current[kbId] === mergedConfig) {
            latestConfigDraftRef.current[kbId] = updated.config;
          }
        })
        .catch((err: unknown) => {
          if (latestConfigDraftRef.current[kbId] === mergedConfig) {
            delete latestConfigDraftRef.current[kbId];
          }
          toast.error(err instanceof ApiError ? err.message : '更新检索配置失败');
        })
        .finally(() => {
          if (configQueueRef.current[kbId] === next) {
            delete configQueueRef.current[kbId];
            if (latestConfigDraftRef.current[kbId] === mergedConfig) {
              delete latestConfigDraftRef.current[kbId];
            }
          }
        });
      configQueueRef.current[kbId] = next;
    },
    [activeKb, updateConfig],
  );
}
