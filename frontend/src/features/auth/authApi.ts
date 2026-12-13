import type {
  AuthTokenResponse,
  AuthUser,
  LoginRequest,
  RegisterRequest,
  SendVerificationCodeResponse,
} from '@/protocol/auth';
import { apiGet, apiPost } from '@/shared/api/http';

export function loginWithPassword(payload: LoginRequest): Promise<AuthTokenResponse> {
  return apiPost<AuthTokenResponse>('/api/auth/login', payload, { skipAuth: true });
}

export function sendVerificationCode(email: string): Promise<SendVerificationCodeResponse> {
  return apiPost<SendVerificationCodeResponse>(
    '/api/auth/send-code',
    { email },
    { skipAuth: true },
  );
}

export function registerAccount(payload: RegisterRequest): Promise<AuthTokenResponse> {
  return apiPost<AuthTokenResponse>('/api/auth/register', payload, { skipAuth: true });
}

export function fetchCurrentUser(): Promise<AuthUser> {
  return apiGet<AuthUser>('/api/auth/me');
}

export function logoutSession(): Promise<void> {
  return apiPost<void>('/api/auth/logout');
}
