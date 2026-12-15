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
import { PERMISSIONS } from '@/features/auth/permissions';
import { ApiError, httpGet, httpPatch, httpPost } from '@/shared/api/http';

const ALL_ADMIN_PERMISSIONS = Object.values(PERMISSIONS);

type RawUserDto = Partial<UserInfo> & {
  id?: number | string;
  role?: string;
};

function normalizeUserInfo(raw: RawUserDto): UserInfo {
  const roles = Array.isArray(raw.roles) && raw.roles.length > 0
    ? raw.roles
    : raw.role
      ? [raw.role === 'member' ? 'user' : raw.role]
      : ['user'];
  const isAdmin = roles.includes('admin') || raw.role === 'admin';
  const permissions = Array.isArray(raw.permissions) && raw.permissions.length > 0
    ? raw.permissions
    : isAdmin
      ? [...ALL_ADMIN_PERMISSIONS]
      : [];
  const parsedId = typeof raw.id === 'number' ? raw.id : Number.parseInt(String(raw.id ?? '0'), 10) || 0;
  return {
    id: parsedId,
    username: raw.username ?? '',
    email: raw.email ?? '',
    roles,
    permissions,
    created_at: raw.created_at ?? null,
  };
}

export async function checkAuthAvailability(params: {
  username?: string;
  email?: string;
}): Promise<AvailabilityCheckResponse> {
  const search = new URLSearchParams();
  if (params.username !== undefined) search.set('username', params.username);
  if (params.email !== undefined) search.set('email', params.email);
  try {
    return await httpGet<AvailabilityCheckResponse>(`/auth/check-availability?${search.toString()}`);
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) {
      return {
        username_available: params.username !== undefined ? true : null,
        email_available: params.email !== undefined ? true : null,
      };
    }
    throw error;
  }
}

export async function sendRegisterEmailCode(payload: SendEmailCodeRequest): Promise<SendEmailCodeResponse> {
  const res = await httpPost<SendEmailCodeRequest, Partial<SendEmailCodeResponse> & { sent?: boolean }>(
    '/auth/send-code',
    payload,
  );
  return {
    ok: res.ok ?? Boolean(res.sent),
    cooldown_seconds: res.cooldown_seconds ?? 60,
  };
}

export async function registerAccount(payload: RegisterRequest): Promise<UserInfo> {
  const res = await httpPost<RegisterRequest & { verification_code: string }, RawUserDto & { user?: RawUserDto }>(
    '/auth/register',
    { ...payload, verification_code: payload.email_code },
  );
  return normalizeUserInfo(res.user ?? res);
}

export async function loginAccount(payload: LoginRequest): Promise<LoginResponse> {
  const res = await httpPost<LoginRequest, Omit<LoginResponse, 'user'> & { user: RawUserDto }>(
    '/auth/login',
    payload,
  );
  return {
    access_token: res.access_token,
    token_type: res.token_type ?? 'Bearer',
    user: normalizeUserInfo(res.user),
  };
}

export async function fetchCurrentUser(): Promise<UserInfo> {
  const raw = await httpGet<RawUserDto>('/auth/me');
  return normalizeUserInfo(raw);
}

export async function updateUserProfile(displayName: string): Promise<{ username: string; email?: string }> {
  return httpPatch<{ display_name: string }, { username: string; email?: string }>('/auth/me', {
    display_name: displayName,
  });
}

export async function changeUserPassword(oldPassword: string, newPassword: string): Promise<{ changed: boolean }> {
  return httpPost<{ old_password: string; new_password: string }, { changed: boolean }>('/auth/change-password', {
    old_password: oldPassword,
    new_password: newPassword,
  });
}

export async function fetchRegistrationStatus(): Promise<RegistrationStatusResponse> {
  try {
    return await httpGet<RegistrationStatusResponse>('/auth/registration-status');
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) {
      return { registration_enabled: true };
    }
    throw error;
  }
}
