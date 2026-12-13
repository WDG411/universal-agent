export type UserRole = 'admin' | 'member' | 'viewer';

export interface AuthUser {
  id: number;
  username: string;
  display_name: string;
  email: string;
  role: UserRole;
  is_active: boolean;
  created_at: string;
}

export interface LoginRequest {
  username: string;
  password: string;
}

export interface RegisterRequest {
  username: string;
  display_name: string;
  email: string;
  password: string;
  verification_code: string;
}

export interface SendVerificationCodeResponse {
  sent: boolean;
  expires_in: number;
}

export interface AuthTokenResponse {
  access_token: string;
  token_type: 'Bearer';
  expires_in: number;
  user: AuthUser;
}

export interface ApiErrorPayload {
  code: string;
  message: string;
  request_id?: string;
}
