// 封装注册、登录、当前用户查询。维护传输层 DTO 与认证仓库之间的边界。

import type { LoginRequest, LoginResponse, RegisterRequest, RegistrationStatusResponse, UserInfo } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { httpGet, httpPost } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。

export function registerAccount(payload: RegisterRequest): Promise<UserInfo> {  // 声明 registerAccount 的调用入口及其输入约定。
  return httpPost<RegisterRequest, UserInfo>('/auth/register', payload);  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export function loginAccount(payload: LoginRequest): Promise<LoginResponse> {  // 声明 loginAccount 的调用入口及其输入约定。
  return httpPost<LoginRequest, LoginResponse>('/auth/login', payload);  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export function fetchCurrentUser(): Promise<UserInfo> {  // 声明 fetchCurrentUser 的调用入口及其输入约定。
  return httpGet<UserInfo>('/auth/me');  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export function fetchRegistrationStatus(): Promise<RegistrationStatusResponse> {
  return httpGet<RegistrationStatusResponse>('/auth/registration-status');
}
