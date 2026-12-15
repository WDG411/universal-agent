// 注册表单组件：组合实时查重与邮箱验证码 Hook，专注账号创建与自动登录流程。

import { ArrowRight, Loader2, Mail } from 'lucide-react';
import { useCallback, useState, type FormEvent } from 'react';
import { ApiError } from '@/shared/api/http';
import { cn } from '@/shared/lib/cn';
import { loginAccount, registerAccount } from '../api';
import { useAvailabilityCheck } from '../hooks/useAvailabilityCheck';
import { useEmailCodeCooldown } from '../hooks/useEmailCodeCooldown';
import { useAuthStore } from '../store';
import { EMAIL_RE, inputToneClass } from '../utils';
import { AvailabilityStatusIcon, FormErrorBanner, PasswordField } from './authFormPrimitives';

type RegisterField = 'username' | 'email' | 'emailCode' | 'password' | 'confirmPassword';
type RegisterErrors = Partial<Record<RegisterField, string>>;

export function RegisterForm() {
  const [username, setUsername] = useState('');
  const [email, setEmail] = useState('');
  const [emailCode, setEmailCode] = useState('');
  const [password, setPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [fieldErrors, setFieldErrors] = useState<RegisterErrors>({});
  const [formError, setFormError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const setSession = useAuthStore((state) => state.setSession);

  const setFieldError = useCallback((field: RegisterField, message?: string) => {
    setFieldErrors((prev) => (prev[field] === message ? prev : { ...prev, [field]: message }));
  }, []);

  const {
    usernameStatus,
    emailStatus,
    setUsernameStatus,
    setEmailStatus,
    verifyUsername,
    verifyEmail,
  } = useAvailabilityCheck({ username, onFieldError: setFieldError });

  const { sendingCode, cooldown, notice, setNotice, sendCode } = useEmailCodeCooldown();

  const passwordMismatch = confirmPassword.length > 0 && password !== confirmPassword;
  const confirmPasswordError = passwordMismatch ? '两次输入的密码不一致' : fieldErrors.confirmPassword;

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setFormError(null);

    const trimmedUsername = username.trim();
    const trimmedEmail = email.trim().toLowerCase();
    const nextErrors: RegisterErrors = {};

    if (trimmedUsername.length < 2) {
      nextErrors.username = '用户名长度不能少于 2 个字符';
    } else if (usernameStatus === 'taken') {
      nextErrors.username = '该用户名已被占用，请更换其他用户名';
    }
    if (!EMAIL_RE.test(trimmedEmail)) {
      nextErrors.email = '请输入正确的邮箱地址';
    } else if (emailStatus === 'taken') {
      nextErrors.email = '该邮箱已被注册，请直接登录或更换邮箱';
    }
    if (!/^\d{6}$/.test(emailCode.trim())) {
      nextErrors.emailCode = '请输入 6 位数字邮箱验证码';
    }
    if (password.length < 6) {
      nextErrors.password = '密码长度不能少于 6 位';
    }
    if (!confirmPassword) {
      nextErrors.confirmPassword = '请再次输入密码以确认';
    } else if (password !== confirmPassword) {
      nextErrors.confirmPassword = '两次输入的密码不一致';
    }

    if (Object.keys(nextErrors).length > 0) {
      setFieldErrors(nextErrors);
      return;
    }

    setFieldErrors({});
    setSubmitting(true);
    try {
      await registerAccount({
        username: trimmedUsername,
        email: trimmedEmail,
        email_code: emailCode.trim(),
        password,
      });
      const loginRes = await loginAccount({ username: trimmedUsername, password });
      setSession(loginRes.access_token, loginRes.user);
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.code === 'USERNAME_ALREADY_EXISTS' || err.code === 'USERNAME_TAKEN') {
          setUsernameStatus('taken');
          setFieldError('username', err.message);
        } else if (err.code === 'EMAIL_ALREADY_EXISTS' || err.code === 'EMAIL_TAKEN') {
          setEmailStatus('taken');
          setFieldError('email', err.message);
        } else if (err.code?.startsWith('EMAIL_CODE')) {
          setFieldError('emailCode', err.message);
        } else {
          setFormError(err.message);
        }
      } else {
        setFormError('网络请求失败，请确认后端服务已启动');
      }
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <form noValidate onSubmit={handleSubmit} className="flex flex-col gap-3">
      <div className="flex flex-col gap-1">
        <label htmlFor="auth-username" className="text-[12px] leading-[16px] font-medium text-on-surface">
          用户名
        </label>
        <div className="relative">
          <input
            id="auth-username"
            type="text"
            value={username}
            aria-invalid={Boolean(fieldErrors.username)}
            aria-describedby={fieldErrors.username ? 'auth-username-error' : undefined}
            onChange={(e) => {
              setUsername(e.target.value);
              setUsernameStatus('idle');
              setFieldError('username', undefined);
              setFormError(null);
            }}
            onBlur={() => void verifyUsername(username)}
            placeholder="输入你的用户名"
            autoFocus
            autoComplete="username"
            className={cn(
              'w-full rounded-[16px] border bg-surface-container-low py-3 pr-9 pl-4 text-[14px] leading-[20px] text-on-surface placeholder:text-on-surface-variant transition-colors focus:bg-surface-container-lowest focus:outline-none focus:ring-2 dark:bg-surface-container dark:focus:bg-surface-container-lowest',
              inputToneClass(Boolean(fieldErrors.username), usernameStatus === 'available'),
            )}
          />
          <AvailabilityStatusIcon status={usernameStatus} hasError={Boolean(fieldErrors.username)} />
        </div>
        {fieldErrors.username ? (
          <p id="auth-username-error" role="alert" className="mt-1 text-xs text-error">
            {fieldErrors.username}
          </p>
        ) : usernameStatus === 'available' ? (
          <p className="mt-1 text-xs text-success">该用户名可以使用</p>
        ) : null}
      </div>

      <div className="flex flex-col gap-1">
        <label htmlFor="auth-email" className="text-[12px] leading-[16px] font-medium text-on-surface">
          邮箱
        </label>
        <div className="relative">
          <Mail
            aria-hidden="true"
            className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-on-surface-variant"
          />
          <input
            id="auth-email"
            type="email"
            value={email}
            aria-invalid={Boolean(fieldErrors.email)}
            aria-describedby={fieldErrors.email ? 'auth-email-error' : undefined}
            onChange={(e) => {
              setEmail(e.target.value);
              setEmailStatus('idle');
              setFieldError('email', undefined);
              setNotice(null);
              setFormError(null);
            }}
            onBlur={() => void verifyEmail(email)}
            placeholder="name@example.com"
            autoComplete="email"
            className={cn(
              'w-full rounded-[16px] border bg-surface-container-low py-3 pr-9 pl-9 text-[14px] leading-[20px] text-on-surface placeholder:text-on-surface-variant transition-colors focus:bg-surface-container-lowest focus:outline-none focus:ring-2 dark:bg-surface-container dark:focus:bg-surface-container-lowest',
              inputToneClass(Boolean(fieldErrors.email), emailStatus === 'available'),
            )}
          />
          <AvailabilityStatusIcon status={emailStatus} hasError={Boolean(fieldErrors.email)} />
        </div>
        {fieldErrors.email ? (
          <p id="auth-email-error" role="alert" className="mt-1 text-xs text-error">
            {fieldErrors.email}
          </p>
        ) : notice ? (
          <p role="status" className="mt-1 text-xs text-success">
            {notice}
          </p>
        ) : null}
      </div>

      <div className="flex flex-col gap-1">
        <label htmlFor="auth-email-code" className="text-[12px] leading-[16px] font-medium text-on-surface">
          邮箱验证码
        </label>
        <div className="flex items-center gap-2">
          <input
            id="auth-email-code"
            type="text"
            inputMode="numeric"
            value={emailCode}
            aria-invalid={Boolean(fieldErrors.emailCode)}
            aria-describedby={fieldErrors.emailCode ? 'auth-email-code-error' : undefined}
            onChange={(e) => {
              setEmailCode(e.target.value.replace(/\D/g, '').slice(0, 6));
              setFieldError('emailCode', undefined);
              setFormError(null);
            }}
            placeholder="6 位验证码"
            maxLength={6}
            autoComplete="one-time-code"
            className={cn(
              'min-w-0 flex-1 rounded-[16px] border bg-surface-container-low px-4 py-3 font-mono text-[13px] leading-[18px] tracking-widest text-on-surface placeholder:font-sans placeholder:tracking-normal placeholder:text-on-surface-variant transition-colors focus:bg-surface-container-lowest focus:outline-none focus:ring-2 dark:bg-surface-container dark:focus:bg-surface-container-lowest',
              inputToneClass(Boolean(fieldErrors.emailCode)),
            )}
          />
          <button
            type="button"
            disabled={sendingCode || cooldown > 0 || !email.trim() || emailStatus === 'taken'}
            onClick={() =>
              void sendCode(email, emailStatus, {
                onFieldError: setFieldError,
                onEmailTaken: () => setEmailStatus('taken'),
                onFormError: setFormError,
              })
            }
            className="inline-flex shrink-0 cursor-pointer items-center justify-center rounded-[16px] border border-outline-variant bg-surface-container-lowest px-4 py-3 text-[12px] leading-[16px] font-medium whitespace-nowrap text-primary transition-colors hover:border-primary hover:bg-secondary-container disabled:cursor-not-allowed disabled:bg-surface-container disabled:text-on-surface-variant/50 dark:bg-surface-container"
          >
            {sendingCode ? (
              <Loader2 className="size-3.5 animate-spin" />
            ) : cooldown > 0 ? (
              `${cooldown}s 后重发`
            ) : (
              '获取验证码'
            )}
          </button>
        </div>
        {fieldErrors.emailCode ? (
          <p id="auth-email-code-error" role="alert" className="mt-1 text-xs text-error">
            {fieldErrors.emailCode}
          </p>
        ) : null}
      </div>

      <PasswordField
        id="auth-password"
        label="密码"
        value={password}
        placeholder="请设置至少 6 位登录密码"
        autoComplete="new-password"
        error={fieldErrors.password}
        toggleShowLabel="显示密码"
        toggleHideLabel="隐藏密码"
        onChange={(value) => {
          setPassword(value);
          setFieldError('password', undefined);
          setFormError(null);
        }}
        onBlur={() => {
          if (password.length > 0 && password.length < 6) {
            setFieldError('password', '密码长度不能少于 6 位');
          }
        }}
      />

      <PasswordField
        id="auth-confirm-password"
        label="确认密码"
        value={confirmPassword}
        placeholder="请再次输入密码（至少 6 位）"
        autoComplete="new-password"
        error={confirmPasswordError}
        toggleShowLabel="显示确认密码"
        toggleHideLabel="隐藏确认密码"
        onChange={(value) => {
          setConfirmPassword(value);
          setFieldError('confirmPassword', undefined);
        }}
      />

      <FormErrorBanner message={formError} />

      <button
        type="submit"
        disabled={submitting || passwordMismatch || usernameStatus === 'taken' || emailStatus === 'taken'}
        className="group mt-1 inline-flex w-full cursor-pointer items-center justify-center gap-2 rounded-full bg-primary px-6 py-3 text-[14px] leading-[20px] font-semibold text-on-primary transition-colors duration-150 hover:bg-primary-container hover:text-on-primary-container focus:outline-none focus-visible:ring-2 focus-visible:ring-primary/30 disabled:cursor-not-allowed disabled:bg-surface-container-high disabled:text-on-surface-variant/50"
      >
        {submitting ? (
          <>
            <Loader2 className="size-4 animate-spin" />
            <span>正在创建账号…</span>
          </>
        ) : (
          <>
            <span>创建账号</span>
            <ArrowRight className="size-4 transition-transform duration-150 group-hover:translate-x-0.5" />
          </>
        )}
      </button>
    </form>
  );
}
