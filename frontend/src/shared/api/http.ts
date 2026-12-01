// 管理 JSON 与表单请求的认证头、状态和统一错误处理。

import type { ApiErrorBody } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { APP_CONFIG } from '@/shared/config/env';  // 引入 @/shared/config/env 提供的能力。
import { getAccessToken, notifyUnauthorized } from './token';  // 引入 ./token 提供的能力。

export class ApiError extends Error {  // 声明 ApiError 的调用入口及其输入约定。
  readonly status: number;  // 补全当前数据结构或表达式的这一项。
  readonly code: string;  // 补全当前数据结构或表达式的这一项。

  constructor(message: string, status: number, code = 'API_ERROR') {  // 执行 constructor，更新或消费当前数据。
    super(message);  // 执行 super，更新或消费当前数据。
    this.name = 'ApiError';  // 补全当前数据结构或表达式的这一项。
    this.status = status;  // 补全当前数据结构或表达式的这一项。
    this.code = code;  // 补全当前数据结构或表达式的这一项。
  }  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 仅浏览器存有访问令牌时加入 Authorization。
function buildHeaders(extra?: HeadersInit): HeadersInit {  // 声明 buildHeaders 的调用入口及其输入约定。
  const token = getAccessToken();  // 计算或保存登录后的访问令牌。
  return {  // 返回这一分支计算出的对象。
    'Content-Type': 'application/json',  // 提供 Content-Type 的值或类型约束。
    ...(token ? { Authorization: `Bearer ${token}` } : {}),  // 展开已有属性，供当前对象或组件复用。
    ...extra,  // 展开已有属性，供当前对象或组件复用。
  };  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。

// 将错误标准化。401 通知全局会话模块清除账号状态。
async function parseError(response: Response): Promise<ApiError> {  // 声明 parseError 的调用入口及其输入约定。
  const body = (await response.json().catch(() => null)) as Partial<ApiErrorBody> | null;  // 计算或保存HTTP 请求正文。
  const message = body?.message ?? `请求失败 (${response.status})`;  // 计算或保存用户发出的本轮消息。
  const code = body?.code ?? 'API_ERROR';  // 计算或保存 code。
  if (response.status === 401) {  // 仅在当前条件满足时执行后续逻辑。
    notifyUnauthorized();  // 执行 notifyUnauthorized，更新或消费当前数据。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return new ApiError(message, response.status, code);  // 以当前分支的结果结束本步骤。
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

  const response = await fetch(url, {  // 计算或保存 response。
    method: 'GET',  // 提供 method 的值或类型约束。
    headers: buildHeaders(),  // 记录需发送的请求头。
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
  const response = await fetch(`${APP_CONFIG.apiBase}${path}`, {  // 计算或保存 response。
    method: 'POST',  // 提供 method 的值或类型约束。
    headers: buildHeaders(),  // 记录需发送的请求头。
    body: JSON.stringify(body),  // 记录HTTP 请求正文。
    signal,  // 补全当前数据结构或表达式的这一项。
  });  // 结束或衔接当前声明、表达式或组件参数。

  if (!response.ok) {  // 仅在当前条件满足时执行后续逻辑。
    throw await parseError(response);  // 将当前失败向请求或组件的错误边界传递。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return (await response.json()) as TRes;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

// 浏览器负责生成 multipart boundary，避免手工 Content-Type 与请求体不一致。
export async function httpPostForm<TRes>(  // 声明 httpPostForm 的调用入口及其输入约定。
  path: string,  // 提供 path 的值或类型约束。
  formData: FormData,  // 提供 formData 的值或类型约束。
  signal?: AbortSignal,  // 记录取消请求和停止读流的信号。
): Promise<TRes> {  // 补全当前数据结构或表达式的这一项。
  const token = getAccessToken();  // 计算或保存登录后的访问令牌。
  const response = await fetch(`${APP_CONFIG.apiBase}${path}`, {  // 计算或保存 response。
    method: 'POST',  // 提供 method 的值或类型约束。
    headers: {  // 记录需发送的请求头。
      ...(token ? { Authorization: `Bearer ${token}` } : {}),  // 展开已有属性，供当前对象或组件复用。
    },  // 结束或衔接当前声明、表达式或组件参数。
    body: formData,  // 记录HTTP 请求正文。
    signal,  // 补全当前数据结构或表达式的这一项。
  });  // 结束或衔接当前声明、表达式或组件参数。

  if (!response.ok) {  // 仅在当前条件满足时执行后续逻辑。
    throw await parseError(response);  // 将当前失败向请求或组件的错误边界传递。
  }  // 结束或衔接当前声明、表达式或组件参数。
  return (await response.json()) as TRes;  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。
