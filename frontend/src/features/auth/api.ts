// 封装注册、登录、当前用户查询。维护传输层 DTO 与认证仓库之间的边界。

import type { LoginRequest, LoginResponse, RegisterRequest, UserInfo } from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';

export function registerAccount(payload: RegisterRequest): Promise<UserInfo> {
  return httpPost<RegisterRequest, UserInfo>('/auth/register', payload);
}

export function loginAccount(payload: LoginRequest): Promise<LoginResponse> {
  return httpPost<LoginRequest, LoginResponse>('/auth/login', payload);
}

export function fetchCurrentUser(): Promise<UserInfo> {
  return httpGet<UserInfo>('/auth/me');
}
