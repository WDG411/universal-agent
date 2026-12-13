// 读取并缓存模型职责目录，检查新版职责字段以识别误连旧后端，并为职责绑定提供 0ms 乐观更新。

import { useIsMutating, useMutation, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query';
import type {
  BailianPlatformQuotasResponse, CatalogReferences, CatalogRole, ClearLocalVoiceProfilesResponse, ImportBailianResponse,
  ModelConsoleResponse, ModelCreate, ModelMetaResponse, ModelSaveResponse, ModelUpdate,
  PlatformCreate, PlatformDelete, PlatformUpdate,
} from '@/protocol/api';
import { voiceConfigKey } from '@/protocol/voice';
import type { JsonValue } from '@/protocol/events';
import { ApiError, httpGet, httpPost } from '@/shared/api/http';
import { getClientPubkeyHeaders } from '@/shared/lib/secretTransport';

// 输入框消费轻量的运行时目录。
const metaQueryKey = ['meta', 'models'] as const;
const roleBindingMutationKey = ['models', 'set-role'] as const;
// 设置页分开缓存完整模型参数和当前账户的管理权限；摘要目录不含 api_key 密文，供首屏自动选角复用。
const consoleQueryKey = ['models', 'console'] as const;
const consoleSummaryQueryKey = ['models', 'console', 'summary'] as const;

async function refreshCatalog(cache: QueryClient) {
  await Promise.all([
    cache.invalidateQueries({ queryKey: consoleQueryKey }),
    cache.invalidateQueries({ queryKey: consoleSummaryQueryKey }),
    cache.invalidateQueries({ queryKey: metaQueryKey }),
    cache.invalidateQueries({ queryKey: voiceConfigKey }),
  ]);
}

function applyOptimisticRoleBinding(cache: QueryClient, role: CatalogRole, modelId: string) {
  const prevConsole = cache.getQueryData<ModelConsoleResponse>(consoleQueryKey);
  const prevMeta = cache.getQueryData<ModelMetaResponse>(metaQueryKey);

  cache.setQueryData<ModelConsoleResponse>(consoleQueryKey, (current) => {
    if (!current) return current;
    return {
      ...current,
      roles: current.roles.map((item) => (
        item.role === role ? { ...item, model_id: modelId } : item
      )),
    };
  });

  cache.setQueryData<ModelMetaResponse>(metaQueryKey, (current) => {
    if (!current) return current;
    return {
      ...current,
      roles: { ...current.roles, [role]: modelId },
      role_options: current.role_options.map((option) => (
        option.role === role ? { ...option, default_model: modelId } : option
      )),
    };
  });

  return { prevConsole, prevMeta };
}

export function useImportBailian() {
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => httpPost<{ id: string }, ImportBailianResponse>(
      '/models/platforms/import-bailian', { id },
    ),
    onSuccess: () => refreshCatalog(cache),
  });
}

export function referencedVoiceModelIds(error: Error | null): string[] {
  if (!(error instanceof ApiError) || error.status !== 409 || error.code !== 'MODEL_IN_USE') return [];
  const detail = error.detail;
  if (!detail || typeof detail !== 'object' || Array.isArray(detail) || detail.dependency !== 'voice_profiles'
    || !Array.isArray(detail.model_ids)) return [];
  return detail.model_ids.filter((id): id is string => typeof id === 'string');
}

function referenceNames(value: JsonValue | undefined): string[] {
  return Array.isArray(value) ? value.filter((name): name is string => typeof name === 'string') : [];
}

export function catalogReferences(error: Error | null): CatalogReferences | undefined {
  if (!(error instanceof ApiError) || error.code !== 'MODEL_IN_USE') return;
  const { detail } = error;
  if (!detail || typeof detail !== 'object' || Array.isArray(detail) || detail.dependency !== 'catalog_references') return;
  const jobs = Array.isArray(detail.ingestion_jobs) ? detail.ingestion_jobs : [];
  return {
    roles: referenceNames(detail.roles),
    knowledge_bases: referenceNames(detail.knowledge_bases),
    ingestion_jobs: jobs.flatMap((job) => {
      if (!job || typeof job !== 'object' || Array.isArray(job)) return [];
      const { file_name, knowledge_base, status } = job;
      if (typeof file_name !== 'string' || typeof knowledge_base !== 'string' || typeof status !== 'string') return [];
      return [{ file_name, knowledge_base, status }];
    }),
  };
}

export function useClearLocalVoiceProfiles() {
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => httpPost<{ id: string }, ClearLocalVoiceProfilesResponse>(
      '/models/clear-local-voice-profiles', { id },
    ),
    onSuccess: () => cache.invalidateQueries({ queryKey: voiceConfigKey }),
  });
}

export class ModelCatalogContractError extends Error {
  constructor() {
    super('当前后端未提供职责模型目录，请检查是否启动了 agent-react 后端');
  }
}

export function useModelCatalog() {
  return useQuery({
    queryKey: metaQueryKey,
    queryFn: async ({ signal }) => {
      const catalog = await httpGet<Partial<ModelMetaResponse> | null>('/meta/models', undefined, signal);
      if (!Array.isArray(catalog?.role_options)) throw new ModelCatalogContractError();
      return { ...catalog, role_options: catalog.role_options };
    },
    staleTime: 60_000,
  });
}

export function useSetRoleBinding() {
  const cache = useQueryClient();
  const isSaving = useIsMutating({ mutationKey: roleBindingMutationKey }) > 0;
  const mutation = useMutation({
    mutationKey: roleBindingMutationKey,
    mutationFn: (body: { role: CatalogRole; model_id: string }) =>
      httpPost<{ role: CatalogRole; model_id: string }, ModelSaveResponse>('/models/set-role', body),
    onMutate: async ({ role, model_id }) => {
      await Promise.all([
        cache.cancelQueries({ queryKey: consoleQueryKey }),
        cache.cancelQueries({ queryKey: metaQueryKey }),
      ]);
      return applyOptimisticRoleBinding(cache, role, model_id);
    },
    onError: (_error, _variables, context) => {
      if (context?.prevConsole) cache.setQueryData(consoleQueryKey, context.prevConsole);
      if (context?.prevMeta) cache.setQueryData(metaQueryKey, context.prevMeta);
    },
    onSuccess: () => {
      void refreshCatalog(cache);
    },
  });
  return { saveRole: mutation.mutate, isSaving };
}

// 首屏自动选角使用的轻量目录：显式跳过 api_key 密文下发与解密，避免非设置页将密钥拉入前端缓存。
export function useModelCatalogSummary(enabled = true) {
  return useQuery({
    queryKey: consoleSummaryQueryKey,
    queryFn: ({ signal }) => httpGet<ModelConsoleResponse>('/models/list?include_secrets=false', undefined, signal),
    enabled,
    staleTime: 60_000,
  });
}

// 管理页读取完整目录与权限位：携带会话临时公钥接收加密后的平台 API Key，密文保留在缓存中，仅在编辑弹窗打开时按需解密。
export function useModelConsole() {
  return useQuery({
    queryKey: consoleQueryKey,
    queryFn: async ({ signal }) => {
      const headers = await getClientPubkeyHeaders();
      return httpGet<ModelConsoleResponse>('/models/list', undefined, signal, headers);
    },
    staleTime: 60_000,
  });
}

type ModelAction =
  | { kind: 'create'; body: ModelCreate }
  | { kind: 'update'; body: ModelUpdate }
  | { kind: 'delete'; body: { id: string; force?: boolean } }
  | { kind: 'role'; body: { role: CatalogRole; model_id: string } }
  | { kind: 'platform-create'; body: PlatformCreate }
  | { kind: 'platform-update'; body: PlatformUpdate }
  | { kind: 'platform-delete'; body: PlatformDelete };

const endpoint: Record<ModelAction['kind'], string> = {
  create: 'create', update: 'update', delete: 'delete', role: 'set-role',
  'platform-create': 'platforms/create', 'platform-update': 'platforms/update', 'platform-delete': 'platforms/delete',
};

export function useModelConsoleAction() {
  const cache = useQueryClient();
  return useMutation({
    mutationFn: ({ kind, body }: ModelAction) => httpPost<typeof body, ModelSaveResponse>(`/models/${endpoint[kind]}`, body),
    onMutate: async (action) => {
      if (action.kind !== 'role') return undefined;
      await Promise.all([
        cache.cancelQueries({ queryKey: consoleQueryKey }),
        cache.cancelQueries({ queryKey: metaQueryKey }),
      ]);
      return applyOptimisticRoleBinding(cache, action.body.role, action.body.model_id);
    },
    onSuccess: (_response, action) => {
      if (action.kind === 'role') {
        void refreshCatalog(cache);
        return;
      }
      return refreshCatalog(cache);
    },
    onError: async (error, action, context) => {
      if (action.kind === 'role') {
        if (context?.prevConsole) cache.setQueryData(consoleQueryKey, context.prevConsole);
        if (context?.prevMeta) cache.setQueryData(metaQueryKey, context.prevMeta);
        return;
      }
      if (action.kind === 'platform-delete' && error instanceof ApiError && error.code === 'MODEL_PLATFORM_MODELS_CHANGED') {
        await cache.invalidateQueries({ queryKey: consoleQueryKey });
      }
    },
  });
}

export function useBailianQuotas() {
  return useMutation({
    mutationFn: (id: string) => httpPost<{ id: string }, BailianPlatformQuotasResponse>('/models/platforms/quotas', { id }),
  });
}
