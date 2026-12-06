// 登录表单组件：独立持有登录输入与校验状态，与注册表单解耦。

import { ArrowRight, Loader2 } from 'lucide-react';
import { useState, type FormEvent } from 'react';
import { ApiError } from '@/shared/api/http';
import { cn } from '@/shared/lib/cn';
import { loginAccount } from '../api';
import { useAuthStore } from '../store';
import { inputToneClass } from '../utils';
import { FormErrorBanner, PasswordField } from './authFormPrimitives';

export function LoginForm() {
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [usernameError, setUsernameError] = useState<string | undefined>();
  const [passwordError, setPasswordError] = useState<string | undefined>();
  const [formError, setFormError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const setSession = useAuthStore((state) => state.setSession);

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setFormError(null);

    const trimmedUsername = username.trim();
    const nextUsernameError = trimmedUsername.length < 2 ? '用户名长度不能少于 2 个字符' : undefined;
    const nextPasswordError = !password ? '请输入登录密码' : undefined;
    setUsernameError(nextUsernameError);
    setPasswordError(nextPasswordError);
    if (nextUsernameError || nextPasswordError) return;

    setSubmitting(true);
    try {
      const loginRes = await loginAccount({ username: trimmedUsername, password });
      setSession(loginRes.access_token, loginRes.user);
    } catch (err) {
      setFormError(err instanceof ApiError ? err.message : '网络请求失败，请确认后端服务已启动');
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <form noValidate onSubmit={handleSubmit} className="flex flex-col gap-4">
      <div>
        <label htmlFor="auth-username" className="mb-1.5 block text-xs font-medium text-[#0F172A]">
          用户名
        </label>
        <input
          id="auth-username"
          type="text"
          value={username}
          aria-invalid={Boolean(usernameError)}
          aria-describedby={usernameError ? 'auth-username-error' : undefined}
          onChange={(e) => {
            setUsername(e.target.value);
            setUsernameError(undefined);
            setFormError(null);
          }}
          onBlur={() => {
            const trimmed = username.trim();
            if (trimmed.length > 0 && trimmed.length < 2) {
              setUsernameError('用户名长度不能少于 2 个字符');
            }
          }}
          placeholder="输入你的用户名"
          autoFocus
          autoComplete="username"
          className={cn(
            'h-11 w-full rounded-lg border bg-[#F1F5F9]/40 px-3.5 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2',
            inputToneClass(Boolean(usernameError)),
          )}
        />
        {usernameError ? (
          <p id="auth-username-error" role="alert" className="mt-1 text-xs text-[#DC2626]">
            {usernameError}
          </p>
        ) : null}
      </div>

      <PasswordField
        id="auth-password"
        label="密码"
        value={password}
        placeholder="输入密码"
        autoComplete="current-password"
        error={passwordError}
        toggleShowLabel="显示密码"
        toggleHideLabel="隐藏密码"
        onChange={(value) => {
          setPassword(value);
          setPasswordError(undefined);
          setFormError(null);
        }}
      />

      <FormErrorBanner message={formError} />

      <button
        type="submit"
        disabled={submitting}
        className="group mt-1 flex h-11 w-full cursor-pointer items-center justify-center gap-2 rounded-full bg-[#1D4ED8] text-[13px] font-medium text-white transition-colors hover:bg-[#2563EB] focus:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30 disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-400"
      >
        {submitting ? (
          <>
            <Loader2 className="size-4 animate-spin" />
            <span>正在验证登录…</span>
          </>
        ) : (
          <>
            <span>下一步</span>
            <ArrowRight className="size-4 transition-transform duration-150 group-hover:translate-x-0.5" />
          </>
        )}
      </button>
    </form>
  );
}
