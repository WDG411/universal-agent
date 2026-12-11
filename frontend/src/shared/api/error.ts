// 统一接口错误文案提取：优先返回后端结构化 ApiError.message，其余未知异常回退至业务兜底文案。

import { ApiError } from './http';

export function getErrorMessage(err: unknown, fallback: string): string {
  return err instanceof ApiError && err.message ? err.message : fallback;
}
