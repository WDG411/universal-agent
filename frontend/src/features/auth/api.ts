// 封装注册、实时查重、发送邮箱验证码、登录、当前用户查询。维护传输层 DTO 与认证仓库之间的边界。

import type {
  AvailabilityCheckResponse,
  LoginRequest,
  LoginResponse,
  RegisterRequest,
  RegistrationStatusResponse,
  SendEmailCodeRequest,
  SendEmailCodeResponse,
  UserInfo,
} from '@/protocol/api';
import { httpGet, httpPost } from '@/shared/api/http';

export function checkAuthAvailability(params: {
  username?: string;
  email?: string;
}): Promise<AvailabilityCheckResponse> {
  const search = new URLSearchParams();
  if (params.username !== undefined) search.set('username', params.username);
  if (params.email !== undefined) search.set('email', params.email);
  return httpGet<AvailabilityCheckResponse>(`/auth/check-availability?${search.toString()}`);
}

export function sendRegisterEmailCode(payload: SendEmailCodeRequest): Promise<SendEmailCodeResponse> {
  return httpPost<SendEmailCodeRequest, SendEmailCodeResponse>('/auth/send-email-code', payload);
}

export function registerAccount(payload: RegisterRequest): Promise<UserInfo> {
  return httpPost<RegisterRequest, UserInfo>('/auth/register', payload);
}

export function loginAccount(payload: LoginRequest): Promise<LoginResponse> {
  return httpPost<LoginRequest, LoginResponse>('/auth/login', payload);
}

export function fetchCurrentUser(): Promise<UserInfo> {
  return httpGet<UserInfo>('/auth/me');
}

export function fetchRegistrationStatus(): Promise<RegistrationStatusResponse> {
  return httpGet<RegistrationStatusResponse>('/auth/registration-status');
}
