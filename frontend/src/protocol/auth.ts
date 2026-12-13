// 认证与账号注册相关 HTTP DTO（网络字段保留 snake_case）。

export interface RegistrationStatusResponse {
  registration_enabled: boolean;
}

export interface AvailabilityCheckResponse {
  username_available?: boolean | null;
  email_available?: boolean | null;
}

export interface SendEmailCodeRequest {
  email: string;
}

export interface SendEmailCodeResponse {
  ok: boolean;
  cooldown_seconds: number;
}

export interface UserInfo {
  id: number;
  username: string;
  email: string;
  roles: string[];
  permissions: string[];
  created_at?: string | null;
}

export interface RegisterRequest {
  username: string;
  email: string;
  email_code: string;
  password: string;
}

export interface LoginRequest {
  username: string;
  password: string;
}

// 登录与刷新使用同一个公开响应，浏览器单独保存 HttpOnly 刷新 Cookie。
export interface LoginResponse {
  access_token: string;
  token_type: string;
  user: UserInfo;
}
