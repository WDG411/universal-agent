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
    const nextUsernameError = trimmedUsername.length < 2 ? '请输入用户名或邮箱' : undefined;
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
      <div className="flex flex-col gap-1">
        <label htmlFor="auth-username" className="text-[12px] leading-[16px] font-medium text-on-surface">
          用户名或邮箱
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
              setUsernameError('请输入用户名或邮箱');
            }
          }}
          placeholder="输入用户名或邮箱"
          autoFocus
          autoComplete="username"
          className={cn(
            'w-full rounded-[16px] border bg-surface-container-low px-4 py-3 text-[14px] leading-[20px] text-on-surface placeholder:text-on-surface-variant transition-colors focus:bg-surface-container-lowest focus:outline-none focus:ring-2 dark:bg-surface-container dark:focus:bg-surface-container-lowest',
            inputToneClass(Boolean(usernameError)),
          )}
        />
        {usernameError ? (
          <p id="auth-username-error" role="alert" className="mt-1 text-xs text-error">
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
        className="group mt-1 inline-flex w-full cursor-pointer items-center justify-center gap-2 rounded-full bg-primary px-6 py-3 text-[14px] leading-[20px] font-semibold text-on-primary transition-colors duration-150 hover:bg-primary-container hover:text-on-primary-container focus:outline-none focus-visible:ring-2 focus-visible:ring-primary/30 disabled:cursor-not-allowed disabled:bg-surface-container-high disabled:text-on-surface-variant/50"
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
