// 按知识库维度串行排队合并检索配置补丁，防止高频连续切换造成请求乱序覆盖。

import { useCallback, useEffect, useRef } from 'react';
import { toast } from 'sonner';
import type { KnowledgeBaseItem } from '@/protocol/api';
import { getErrorMessage } from '@/shared/api/error';

export type UpdateConfigFn = (payload: {
  kb_id: string;
  config: KnowledgeBaseItem['config'];
}) => Promise<KnowledgeBaseItem>;

export interface QueuedConfigRunner {
  enqueue: (
    kb: Pick<KnowledgeBaseItem, 'kb_id' | 'config'>,
    patch: Partial<KnowledgeBaseItem['config']>,
  ) => Promise<void>;
  getDraft: (kbId: string) => KnowledgeBaseItem['config'] | undefined;
}

export function createQueuedConfigRunner(
  updateConfig: UpdateConfigFn,
  onError: (message: string) => void,
): QueuedConfigRunner {
  const latestDraftByKb: Record<string, KnowledgeBaseItem['config']> = {};
  const queueByKb: Record<string, Promise<void>> = {};

  return {
    enqueue(kb, patch) {
      const kbId = kb.kb_id;
      const baseConfig = latestDraftByKb[kbId] ?? kb.config;
      const mergedConfig = { ...baseConfig, ...patch };
      latestDraftByKb[kbId] = mergedConfig;

      const prev = queueByKb[kbId] ?? Promise.resolve();
      const next = prev
        .catch(() => undefined)
        .then(async () => {
          const updated = await updateConfig({
            kb_id: kbId,
            config: mergedConfig,
          });
          if (latestDraftByKb[kbId] === mergedConfig) {
            latestDraftByKb[kbId] = updated.config;
          }
        })
        .catch((err: unknown) => {
          if (latestDraftByKb[kbId] === mergedConfig) {
            delete latestDraftByKb[kbId];
          }
          onError(getErrorMessage(err, '更新检索配置失败'));
        })
        .finally(() => {
          if (queueByKb[kbId] === next) {
            delete queueByKb[kbId];
            if (latestDraftByKb[kbId] === mergedConfig) {
              delete latestDraftByKb[kbId];
            }
          }
        });
      queueByKb[kbId] = next;
      return next;
    },
    getDraft(kbId) {
      return latestDraftByKb[kbId];
    },
  };
}

export function useQueuedKnowledgeConfig(
  activeKb: KnowledgeBaseItem | undefined,
  updateConfig: UpdateConfigFn,
) {
  const runnerRef = useRef<QueuedConfigRunner | null>(null);
  const updateConfigRef = useRef<UpdateConfigFn>(updateConfig);

  useEffect(() => {
    updateConfigRef.current = updateConfig;
  }, [updateConfig]);

  return useCallback(
    (patch: Partial<KnowledgeBaseItem['config']>) => {
      if (!activeKb) return;
      if (!runnerRef.current) {
        runnerRef.current = createQueuedConfigRunner(
          (payload) => updateConfigRef.current(payload),
          (msg) => toast.error(msg),
        );
      }
      void runnerRef.current.enqueue(activeKb, patch);
    },
    [activeKb],
  );
}
