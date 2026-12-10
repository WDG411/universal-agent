// 首次使用或存在未配置默认职责时，自动按「额度最大 → 过期/刷新最快 → 名称排序」绑定可用模型。

import { useEffect, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { CatalogRole, ModelSaveResponse } from '@/protocol/api';
import { httpPost } from '@/shared/api/http';
import { useModelCatalogSummary } from './api';
import { pickBestModel } from './autoSelect';

export function useAutoSelectDefaultRoles(enabled = true) {
  const queryClient = useQueryClient();
  const { data: catalog } = useModelCatalogSummary(enabled);
  const attemptedRef = useRef<Set<string>>(new Set());
  const inFlightRef = useRef(false);

  useEffect(() => {
    if (!enabled || !catalog || !catalog.can_manage || !catalog.models.length || inFlightRef.current) return;

    const providerRequiresKey = new Map(
      catalog.providers.map((provider) => [provider.name, provider.requires_api_key]),
    );
    const availablePlatforms = new Set(
      catalog.platforms
        .filter((platform) => platform.has_api_key || !providerRequiresKey.get(platform.provider))
        .map((platform) => platform.id),
    );
    const enabledModels = catalog.models.filter(
      (model) => model.enabled && availablePlatforms.has(model.platform_id),
    );
    if (!enabledModels.length) return;

    const pendingBindings: Array<{ role: CatalogRole; model_id: string }> = [];
    const nowMs = Date.now();
    for (const role of catalog.roles) {
      if (role.model_id) continue;
      const candidates = enabledModels.filter((model) => model.kind === role.kind);
      const best = pickBestModel(candidates, nowMs);
      if (!best) continue;
      const attemptKey = `${role.role}:${best.id}`;
      if (attemptedRef.current.has(attemptKey)) continue;
      attemptedRef.current.add(attemptKey);
      pendingBindings.push({ role: role.role, model_id: best.id });
    }

    if (!pendingBindings.length) return;

    let cancelled = false;
    inFlightRef.current = true;

    void (async () => {
      let updated = false;
      try {
        for (const binding of pendingBindings) {
          if (cancelled) break;
          try {
            await httpPost<{ role: CatalogRole; model_id: string }, ModelSaveResponse>('/models/set-role', binding);
            updated = true;
          } catch {
            // 单个职责绑定失败不阻断其余职责，避免静默初始化影响页面使用。
          }
        }
      } finally {
        inFlightRef.current = false;
        if (updated) {
          await Promise.all([
            queryClient.invalidateQueries({ queryKey: ['models', 'console'] }),
            queryClient.invalidateQueries({ queryKey: ['models', 'console', 'summary'] }),
            queryClient.invalidateQueries({ queryKey: ['meta', 'models'] }),
          ]);
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [catalog, enabled, queryClient]);
}
