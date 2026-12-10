// HTTP 请求与响应 DTO 聚合出口（Barrel）。
// 各业务域已分别拆至 auth.ts / conversations.ts / models.ts / knowledge.ts / console.ts，
// 此处统一重导出以保持既有导入路径零破坏。

import type { JsonValue } from './events';

export interface ApiErrorBody {
  code: string;
  message: string;
  detail?: JsonValue;
}

export interface OkResponse {
  ok: boolean;
}

export * from './auth';
export * from './console';
export * from './conversations';
export * from './knowledge';
export * from './models';
