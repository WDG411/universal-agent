// 管理 JSON 与表单请求的认证头、状态和统一错误处理。

import type { ApiErrorBody } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { APP_CONFIG } from '@/shared/config/env';  // 引入 @/shared/config/env 提供的能力。
import { authorizedFetch } from './token';  // 引入 ./token 提供的能力。

export class ApiError extends Error {  // 声明 ApiError 的调用入口及其输入约定。
  readonly status: number;  // 补全当前数据结构或表达式的这一项。
  readonly code: string;  // 补全当前数据结构或表达式的这一项。
  readonly detail: ApiErrorBody['detail'];

  constructor(message: string, status: number, code = 'API_ERROR', detail?: ApiErrorBody['detail']) {
    super(message);  // 执行 super，更新或消费当前数据。
    this.name = 'ApiError';  // 补全当前数据结构或表达式的这一项。
    this.status = status;  // 补全当前数据结构或表达式的这一项。
    this.code = code;  // 补全当前数据结构或表达式的这一项。
    this.detail = detail;
  }  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 将底层已处理鉴权重试的最终错误标准化。
async function parseError(response: Response): Promise<ApiError> {  // 声明 parseError 的调用入口及其输入约定。
  const body = (await response.json().catch(() => null)) as Partial<ApiErrorBody> | null;  // 计算或保存HTTP 请求正文。
  const message = body?.message ?? `请求失败 (${response.status})`;  // 计算或保存用户发出的本轮消息。
  const code = body?.code ?? 'API_ERROR';  // 计算或保存 code。
  return new ApiError(message, response.status, code, body?.detail);
}  // 结束或衔接当前声明、表达式或组件参数。

// 查询参数按 URL 编码，AbortSignal 将缓存取消传播到请求。
export async function httpGet<T>(  // 声明 httpGet 的调用入口及其输入约定。
  path: string,  // 提供 path 的值或类型约束。
  params?: Record<string, string | number | undefined>,  // 提供 params 的值或类型约束。
  signal?: AbortSignal,  // 记录取消请求和停止读流的信号。
): Promise<T> {  // 补全当前数据结构或表达式的这一项。
  const search = new URLSearchParams();  // 计算或保存 search。
  if (params) {  // 仅在当前条件满足时执行后续逻辑。
    Object.entries(params).forEach(([key, value]) => {  // 执行 Object.entries，更新或消费当前数据。
      if (value !== undefined) {  // 仅在当前条件满足时执行后续逻辑。
        search.set(key, String(value));  // 执行 search.set，更新或消费当前数据。
      }  // 结束或衔接当前声明、表达式或组件参数。
    });  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。
  const query = search.toString();  // 计算或保存 query。
  const url = `${APP_CONFIG.apiBase}${path}${query ? `?${query}` : ''}`;  // 计算或保存请求或引用的目标地址。

  const response = await authorizedFetch(url, {  // 计算或保存 response。
    method: 'GET',  // 发起只读查询。
    headers: { 'Content-Type': 'application/json' },  // 由统一入口设置授权。
    signal,  // 补全当前数据结构或表达式的这一项。
  });  // 结束或衔接当前声明、表达式或组件参数。

  if (!response.ok) {  // 仅在当前条件满足时执行后续逻辑。
    throw await parseError(response);  // 将当前失败向请求或组件的错误边界传递。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return (await response.json()) as T;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export async function httpPost<TReq, TRes>(  // 声明 httpPost 的调用入口及其输入约定。
  path: string,  // 提供 path 的值或类型约束。
  body: TReq,  // 记录HTTP 请求正文。
  signal?: AbortSignal,  // 记录取消请求和停止读流的信号。
): Promise<TRes> {  // 补全当前数据结构或表达式的这一项。
  const response = await httpPostResponse(path, body, signal);
  return (await response.json()) as TRes;
}

export async function httpPostResponse<TReq>(path: string, body: TReq, signal?: AbortSignal): Promise<Response> {
  const response = await authorizedFetch(`${APP_CONFIG.apiBase}${path}`, {  // 发起带单飞刷新保护的写请求。
    method: 'POST',  // 提交 RPC 命令。
    headers: { 'Content-Type': 'application/json' },  // RPC 写操作使用 JSON。
    body: JSON.stringify(body),  // 请求体可在刷新后重放。
    signal,  // 透传取消信号。
  }, path !== '/auth/login' && path !== '/auth/register');  // 公开凭证错误直接交给登录页。

  if (!response.ok) {  // 仅在当前条件满足时执行后续逻辑。
    throw await parseError(response);  // 将当前失败向请求或组件的错误边界传递。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return response;
}  // 结束或衔接当前声明、表达式或组件参数。

// 浏览器负责生成 multipart boundary，避免手工 Content-Type 与请求体不一致。
export async function httpPostForm<TRes>(  // 声明 httpPostForm 的调用入口及其输入约定。
  path: string,  // 提供 path 的值或类型约束。
  formData: FormData,  // 提供 formData 的值或类型约束。
  signal?: AbortSignal,  // 记录取消请求和停止读流的信号。
): Promise<TRes> {  // 补全当前数据结构或表达式的这一项。
  const response = await authorizedFetch(`${APP_CONFIG.apiBase}${path}`, {  // 表单使用同一鉴权重试入口。
    method: 'POST',  // 使用 RPC 写操作。
    body: formData,  // 记录HTTP 请求正文。
    signal,  // 补全当前数据结构或表达式的这一项。
  });  // 结束或衔接当前声明、表达式或组件参数。

  if (!response.ok) {  // 仅在当前条件满足时执行后续逻辑。
    throw await parseError(response);  // 将当前失败向请求或组件的错误边界传递。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return (await response.json()) as TRes;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。
