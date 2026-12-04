// 读取并缓存模型职责目录，检查新版职责字段以识别误连旧后端。

import { useIsMutating, useMutation, useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query';
import type {
  BailianPlatformQuotasResponse, CatalogReferences, CatalogRole, ClearLocalVoiceProfilesResponse, ImportBailianResponse,
  ModelConsoleResponse, ModelCreate, ModelMetaResponse, ModelSaveResponse, ModelUpdate,
  PlatformCreate, PlatformDelete, PlatformUpdate,
} from '@/protocol/api';
import { voiceConfigKey } from '@/protocol/voice';
import type { JsonValue } from '@/protocol/events';
import { ApiError, httpGet, httpPost } from '@/shared/api/http';

// 输入框消费轻量的运行时目录。
const metaQueryKey = ['meta', 'models'] as const;  // 计算或保存 metaQueryKey。
const roleBindingMutationKey = ['models', 'set-role'] as const;
// 设置页分开缓存完整模型参数和当前账户的管理权限。
const consoleQueryKey = ['models', 'console'] as const;  // 计算或保存 consoleQueryKey。

async function refreshCatalog(cache: QueryClient) {
  await Promise.all([
    cache.invalidateQueries({ queryKey: consoleQueryKey }),
    cache.invalidateQueries({ queryKey: metaQueryKey }),
    cache.invalidateQueries({ queryKey: voiceConfigKey }),
  ]);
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

export class ModelCatalogContractError extends Error {  // 声明 ModelCatalogContractError 的调用入口及其输入约定。
  constructor() {  // 执行 constructor，更新或消费当前数据。
    super('当前后端未提供职责模型目录，请检查是否启动了 agent-react 后端。');  // 执行 super，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useModelCatalog() {  // 声明 useModelCatalog 的调用入口及其输入约定。
  return useQuery({  // 以当前分支的结果结束本步骤。
    // 复用同一个键供模型选择界面与修改后的缓存失效。
    queryKey: metaQueryKey,  // 记录以稳定键组织服务端缓存。
    queryFn: async ({ signal }) => {  // 记录执行获取最新数据的请求。
      const catalog = await httpGet<Partial<ModelMetaResponse> | null>('/meta/models', undefined, signal);  // 计算或保存 catalog。
      if (!Array.isArray(catalog?.role_options)) throw new ModelCatalogContractError();  // 仅在当前条件满足时执行后续逻辑。
      return { ...catalog, role_options: catalog.role_options };  // 返回这一分支计算出的对象。
    },  // 结束或衔接当前声明、表达式或组件参数。
    staleTime: 60_000,  // 记录定义缓存数据被视为新鲜的时间。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useSetRoleBinding() {
  const cache = useQueryClient();
  const isSaving = useIsMutating({ mutationKey: roleBindingMutationKey }) > 0;
  const mutation = useMutation({
    mutationKey: roleBindingMutationKey,
    mutationFn: (body: { role: CatalogRole; model_id: string }) =>
      httpPost<{ role: CatalogRole; model_id: string }, ModelSaveResponse>('/models/set-role', body),
    onSuccess: (_response, { role, model_id }) => {
      cache.setQueryData<ModelMetaResponse>(metaQueryKey, (current) => {
        if (!current) return current;
        return {
          ...current,
          roles: { ...current.roles, [role]: model_id },
          role_options: current.role_options.map((option) => (
            option.role === role ? { ...option, default_model: model_id } : option
          )),
        };
      });
      return refreshCatalog(cache);
    },
  });
  return { saveRole: mutation.mutate, isSaving };
}

// 管理页读取完整目录与权限位。编辑完成后同步失效管理页和对话职责缓存。
export function useModelConsole() {  // 声明 useModelConsole 的调用入口及其输入约定。
  return useQuery({  // 以当前分支的结果结束本步骤。
    // 读取设置页目录，登录退出时由工作台清理同一 QueryClient。
    queryKey: consoleQueryKey,  // 记录以稳定键组织服务端缓存。
    queryFn: ({ signal }) => httpGet<ModelConsoleResponse>('/models/list', undefined, signal),  // 记录执行获取最新数据的请求。
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

type ModelAction =  // 声明 ModelAction 的调用入口及其输入约定。
  | { kind: 'create'; body: ModelCreate }  // 允许这一个类型或状态分支。
  | { kind: 'update'; body: ModelUpdate }  // 允许这一个类型或状态分支。
  | { kind: 'delete'; body: { id: string } }  // 允许这一个类型或状态分支。
  | { kind: 'role'; body: { role: CatalogRole; model_id: string } }  // 允许这一个类型或状态分支。
  | { kind: 'platform-create'; body: PlatformCreate }  // 允许这一个类型或状态分支。
  | { kind: 'platform-update'; body: PlatformUpdate }  // 允许这一个类型或状态分支。
  | { kind: 'platform-delete'; body: PlatformDelete };

const endpoint: Record<ModelAction['kind'], string> = {  // 计算或保存 endpoint。
  create: 'create', update: 'update', delete: 'delete', role: 'set-role',  // 提供 create 的值或类型约束。
  'platform-create': 'platforms/create', 'platform-update': 'platforms/update', 'platform-delete': 'platforms/delete',  // 提供 platform-create 的值或类型约束。
};  // 结束或衔接当前声明、表达式或组件参数。

export function useModelConsoleAction() {  // 声明 useModelConsoleAction 的调用入口及其输入约定。
  const cache = useQueryClient();  // 从 Hook 取得并跟踪 cache。
  return useMutation({  // 以当前分支的结果结束本步骤。
    // 前端通过协议规定的 POST 动作提交。模型操作和职责命令复用同一保存状态。
    mutationFn: ({ kind, body }: ModelAction) => httpPost<typeof body, ModelSaveResponse>(`/models/${endpoint[kind]}`, body),  // 提供 mutationFn 的值或类型约束。
    onSuccess: () => refreshCatalog(cache),
    onError: async (error, action) => {
      if (action.kind === 'platform-delete' && error instanceof ApiError && error.code === 'MODEL_PLATFORM_MODELS_CHANGED') {
        await cache.invalidateQueries({ queryKey: consoleQueryKey });
      }
    },
  });  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

export function useBailianQuotas() {
  return useMutation({
    mutationFn: (id: string) => httpPost<{ id: string }, BailianPlatformQuotasResponse>('/models/platforms/quotas', { id }),
  });
}
