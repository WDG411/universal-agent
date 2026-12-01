// 读取并缓存模型职责目录，检查新版职责字段以识别误连旧后端。

import { useQuery } from '@tanstack/react-query';
import type { ModelMetaResponse } from '@/protocol/api';
import { httpGet } from '@/shared/api/http';

export class ModelCatalogContractError extends Error {
  constructor() {
    super('当前后端未提供职责模型目录，请检查是否启动了 agent-react 后端。');
  }
}

export function useModelCatalog() {
  return useQuery({
    queryKey: ['meta', 'models'],
    queryFn: async ({ signal }) => {
      const catalog = await httpGet<Partial<ModelMetaResponse> | null>('/meta/models', undefined, signal);
      if (!Array.isArray(catalog?.role_options)) throw new ModelCatalogContractError();
      return { ...catalog, role_options: catalog.role_options };
    },
    staleTime: 60_000,
  });
}
