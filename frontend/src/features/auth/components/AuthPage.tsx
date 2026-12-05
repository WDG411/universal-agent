// 登录与注册认证页（桌面分屏、移动端首屏直达表单）。
// 注册模式支持用户名/邮箱实时查重，并将全部字段级校验与服务端错误就地展示在对应输入框下方。

import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  AlertCircle,
  ArrowRight,
  CheckCircle2,
  Eye,
  EyeOff,
  Loader2,
  Mail,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import authShowcaseImg from '@/assets/auth-showcase.jpg';
import { ApiError } from '@/shared/api/http';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { cn } from '@/shared/lib/cn';
import {
  checkAuthAvailability,
  fetchRegistrationStatus,
  loginAccount,
  registerAccount,
  sendRegisterEmailCode,
} from '../api';
import { useAuthStore } from '../store';

type AuthMode = 'login' | 'register';
type FieldName = 'username' | 'email' | 'emailCode' | 'password' | 'confirmPassword';
type FieldErrors = Partial<Record<FieldName, string>>;
type AvailabilityStatus = 'idle' | 'checking' | 'available' | 'taken';

const EMAIL_RE = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;

const CAPABILITY_CARDS = [
  { label: '模型编排', value: '按场景自由切换', tone: 'text-[#0F172A]' },
  { label: '知识检索', value: '双路召回可溯源', tone: 'text-[#0F766E]' },
  { label: '数据隐私', value: '独立密钥隔离', tone: 'text-[#1D4ED8]' },
] as const;

function inputToneClass(hasError: boolean, isValid?: boolean): string {
  if (hasError) {
    return 'border-[#DC2626] focus:border-[#DC2626] focus:ring-[#DC2626]/20';
  }
  if (isValid) {
    return 'border-[#10B981] focus:border-[#059669] focus:ring-[#10B981]/20';
  }
  return 'border-[#E2E8F0] focus:border-[#1D4ED8] focus:ring-[#1D4ED8]/20';
}

export function AuthPage() {
  const [mode, setMode] = useState<AuthMode>('login');
  const registrationQuery = useQuery({
    queryKey: ['auth', 'registration-status'],
    queryFn: fetchRegistrationStatus,
  });
  const registrationEnabled = registrationQuery.data?.registration_enabled ?? true;
  const effectiveMode: AuthMode = registrationEnabled ? mode : 'login';

  const [username, setUsername] = useState('');
  const [email, setEmail] = useState('');
  const [emailCode, setEmailCode] = useState('');
  const [password, setPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [showConfirmPassword, setShowConfirmPassword] = useState(false);

  const [fieldErrors, setFieldErrors] = useState<FieldErrors>({});
  const [formError, setFormError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const [usernameStatus, setUsernameStatus] = useState<AvailabilityStatus>('idle');
  const [emailStatus, setEmailStatus] = useState<AvailabilityStatus>('idle');
  const usernameCheckSeq = useRef(0);
  const emailCheckSeq = useRef(0);

  const [sendingCode, setSendingCode] = useState(false);
  const [cooldown, setCooldown] = useState(0);
  const [submitting, setSubmitting] = useState(false);

  const setSession = useAuthStore((state) => state.setSession);

  useEffect(() => {
    if (cooldown <= 0) return;
    const timer = window.setInterval(() => {
      setCooldown((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [cooldown]);

  const setFieldError = useCallback((field: FieldName, message?: string) => {
    setFieldErrors((prev) => {
      if (prev[field] === message) return prev;
      return { ...prev, [field]: message };
    });
  }, []);

  const verifyUsernameAvailability = useCallback(
    async (rawUsername: string) => {
      const trimmed = rawUsername.trim();
      if (effectiveMode !== 'register') return;
      if (trimmed.length === 0) {
        setUsernameStatus('idle');
        return;
      }
      if (trimmed.length < 2) {
        setUsernameStatus('idle');
        setFieldError('username', '用户名长度不能少于 2 个字符');
        return;
      }

      const seq = ++usernameCheckSeq.current;
      setUsernameStatus('checking');
      try {
        const res = await checkAuthAvailability({ username: trimmed });
        if (seq !== usernameCheckSeq.current) return;
        if (res.username_available === false) {
          setUsernameStatus('taken');
          setFieldError('username', '该用户名已被占用，请更换其他用户名');
        } else if (res.username_available === true) {
          setUsernameStatus('available');
          setFieldError('username', undefined);
        } else {
          setUsernameStatus('idle');
        }
      } catch {
        if (seq !== usernameCheckSeq.current) return;
        setUsernameStatus('idle');
      }
    },
    [effectiveMode, setFieldError],
  );

  const verifyEmailAvailability = useCallback(
    async (rawEmail: string) => {
      const trimmed = rawEmail.trim().toLowerCase();
      if (effectiveMode !== 'register') return;
      if (trimmed.length === 0) {
        setEmailStatus('idle');
        return;
      }
      if (!EMAIL_RE.test(trimmed)) {
        setEmailStatus('idle');
        setFieldError('email', '请输入正确的邮箱地址');
        return;
      }

      const seq = ++emailCheckSeq.current;
      setEmailStatus('checking');
      try {
        const res = await checkAuthAvailability({ email: trimmed });
        if (seq !== emailCheckSeq.current) return;
        if (res.email_available === false) {
          setEmailStatus('taken');
          setFieldError('email', '该邮箱已被注册，请直接登录或更换邮箱');
        } else if (res.email_available === true) {
          setEmailStatus('available');
          setFieldError('email', undefined);
        } else {
          setEmailStatus('idle');
        }
      } catch {
        if (seq !== emailCheckSeq.current) return;
        setEmailStatus('idle');
      }
    },
    [effectiveMode, setFieldError],
  );

  // 注册模式下输入停顿 450ms 后自动实时校验用户名可用性
  useEffect(() => {
    if (effectiveMode !== 'register') return;
    const trimmed = username.trim();
    if (trimmed.length < 2) {
      usernameCheckSeq.current += 1;
      return;
    }
    const timer = window.setTimeout(() => {
      void verifyUsernameAvailability(trimmed);
    }, 450);
    return () => window.clearTimeout(timer);
  }, [effectiveMode, username, verifyUsernameAvailability]);

  const passwordMismatch =
    effectiveMode === 'register' && confirmPassword.length > 0 && password !== confirmPassword;

  function switchMode(nextMode: AuthMode) {
    if (nextMode === mode) return;
    usernameCheckSeq.current += 1;
    emailCheckSeq.current += 1;
    setMode(nextMode);
    setFieldErrors({});
    setFormError(null);
    setNotice(null);
    setUsernameStatus('idle');
    setEmailStatus('idle');
    setConfirmPassword('');
    setEmailCode('');
  }

  async function handleSendCode() {
    setFormError(null);
    setNotice(null);
    const trimmedEmail = email.trim().toLowerCase();
    if (!EMAIL_RE.test(trimmedEmail)) {
      setFieldError('email', '请先输入正确的邮箱地址');
      return;
    }
    if (emailStatus === 'taken') {
      setFieldError('email', '该邮箱已被注册，请直接登录或更换邮箱');
      return;
    }

    setSendingCode(true);
    try {
      const res = await sendRegisterEmailCode({ email: trimmedEmail });
      setFieldError('email', undefined);
      setFieldError('emailCode', undefined);
      setCooldown(res.cooldown_seconds || 60);
      setNotice(`验证码已发送至 ${trimmedEmail}，5 分钟内有效`);
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.code === 'EMAIL_ALREADY_EXISTS') {
          setEmailStatus('taken');
          setFieldError('email', err.message);
        } else if (err.code?.startsWith('EMAIL_CODE')) {
          setFieldError('emailCode', err.message);
        } else {
          setFormError(err.message);
        }
      } else {
        setFormError('发送验证码失败，请稍后重试');
      }
    } finally {
      setSendingCode(false);
    }
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setFormError(null);

    const trimmedUsername = username.trim();
    const nextErrors: FieldErrors = {};

    if (trimmedUsername.length < 2) {
      nextErrors.username = '用户名长度不能少于 2 个字符';
    } else if (effectiveMode === 'register' && usernameStatus === 'taken') {
      nextErrors.username = '该用户名已被占用，请更换其他用户名';
    }

    if (effectiveMode === 'register') {
      const trimmedEmail = email.trim().toLowerCase();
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
    } else if (!password) {
      nextErrors.password = '请输入登录密码';
    }

    if (Object.keys(nextErrors).length > 0) {
      setFieldErrors(nextErrors);
      return;
    }

    setFieldErrors({});
    setSubmitting(true);
    try {
      if (effectiveMode === 'register') {
        await registerAccount({
          username: trimmedUsername,
          email: email.trim().toLowerCase(),
          email_code: emailCode.trim(),
          password,
        });
      }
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

  const usernameError = fieldErrors.username;
  const emailError = fieldErrors.email;
  const emailCodeError = fieldErrors.emailCode;
  const passwordError = fieldErrors.password;
  const confirmPasswordError = passwordMismatch
    ? '两次输入的密码不一致'
    : fieldErrors.confirmPassword;

  return (
    <div className="slate-ambient-bg flex min-h-full w-full flex-col justify-between text-[#0F172A] antialiased">
      {/* 顶部导航条 */}
      <header className="flex h-13 w-full shrink-0 items-center justify-between border-b border-[#E2E8F0]/75 bg-white/80 px-4 backdrop-blur-md sm:h-14 sm:px-6 lg:px-12">
        <div className="flex items-center gap-2.5 sm:gap-3">
          <BrandLogo size="xs" />
          <span className="font-headline text-[15px] font-semibold tracking-tight text-[#0F172A]">
            Universal Agent
          </span>
        </div>
      </header>

      {/* 居中分屏矩阵卡片：移动端隐藏展示图直达表单 */}
      <main className="flex flex-1 items-center justify-center px-3 py-5 sm:px-8 sm:py-10">
        <motion.div
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.24, ease: [0.2, 0, 0, 1] }}
          className="grid w-full max-w-md grid-cols-1 overflow-hidden rounded-2xl border border-[#E2E8F0] bg-white shadow-[0_20px_60px_rgba(15,23,42,0.06)] lg:max-w-5xl lg:grid-cols-12"
        >
          {/* 左侧：产品展示矩阵（仅大屏展示） */}
          <div className="hidden flex-col justify-between border-r border-[#E2E8F0] bg-[#F1F5F9]/50 p-8 lg:col-span-7 lg:flex">
            <div className="overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
              <img
                src={authShowcaseImg}
                alt="Universal Agent 多模型与知识库协同工作台"
                className="aspect-[4/3] w-full object-cover"
              />
              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[#E2E8F0] bg-white px-4 py-3">
                <div>
                  <p className="text-[11px] font-medium text-[#1D4ED8]">一站式智能体空间</p>
                  <h2 className="font-headline mt-0.5 text-[15px] font-semibold text-[#0F172A]">
                    多模型对话、私有知识库与可控执行
                  </h2>
                </div>
              </div>
            </div>

            <div className="mt-5 grid grid-cols-3 gap-3">
              {CAPABILITY_CARDS.map((card) => (
                <div
                  key={card.label}
                  className="rounded-lg border border-[#E2E8F0] bg-white p-3"
                >
                  <div className="text-[11px] font-medium text-[#475569]">{card.label}</div>
                  <div className={cn('mt-1 text-xs font-medium', card.tone)}>{card.value}</div>
                </div>
              ))}
            </div>
          </div>

          {/* 右侧：登录 / 创建账号表单 */}
          <div className="flex flex-col justify-center bg-white p-5 sm:p-8 lg:col-span-5 lg:p-10">
            <div className="mb-5 sm:mb-6">
              <h1 className="font-headline text-xl font-semibold tracking-tight text-[#0F172A] sm:text-2xl">
                {effectiveMode === 'login' ? '登录 Universal Agent' : '创建 Universal Agent 账号'}
              </h1>
              <p className="mt-1.5 text-[13px] text-[#475569]">
                {effectiveMode === 'login'
                  ? '使用你的账号继续访问个人工作台'
                  : '完成邮箱验证后即可管理模型配置与私有文档'}
              </p>
            </div>

            {registrationEnabled ? (
              <div
                role="tablist"
                aria-label="认证模式切换"
                className="relative mb-5 grid grid-cols-2 gap-1 rounded-full bg-[#F1F5F9] p-1 sm:mb-6"
              >
                {(['login', 'register'] as const).map((item) => {
                  const active = effectiveMode === item;
                  return (
                    <button
                      key={item}
                      type="button"
                      role="tab"
                      aria-selected={active}
                      onClick={() => switchMode(item)}
                      className={cn(
                        'relative cursor-pointer rounded-full py-2 text-xs font-medium transition-colors duration-200 focus:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30',
                        active ? 'text-[#1D4ED8]' : 'text-[#475569] hover:text-[#0F172A]',
                      )}
                    >
                      {active && (
                        <motion.span
                          layoutId="auth-mode-pill"
                          transition={{ type: 'spring', stiffness: 480, damping: 36 }}
                          className="absolute inset-0 rounded-full bg-white shadow-sm"
                        />
                      )}
                      <span className="relative z-10">{item === 'login' ? '登录' : '创建账号'}</span>
                    </button>
                  );
                })}
              </div>
            ) : (
              <p className="mb-5 rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] px-3.5 py-2.5 text-xs text-[#475569]">
                当前已关闭新用户注册，请使用已有账号登录。
              </p>
            )}

            <form noValidate onSubmit={handleSubmit} className="flex flex-col gap-4">
              {/* 用户名 */}
              <div>
                <label
                  htmlFor="auth-username"
                  className="mb-1.5 block text-xs font-medium text-[#0F172A]"
                >
                  用户名
                </label>
                <div className="relative">
                  <input
                    id="auth-username"
                    type="text"
                    value={username}
                    aria-invalid={Boolean(usernameError)}
                    aria-describedby={usernameError ? 'auth-username-error' : undefined}
                    onChange={(e) => {
                      setUsername(e.target.value);
                      setUsernameStatus('idle');
                      setFieldError('username', undefined);
                      setFormError(null);
                    }}
                    onBlur={() => {
                      const trimmed = username.trim();
                      if (effectiveMode === 'register') {
                        void verifyUsernameAvailability(trimmed);
                      } else if (trimmed.length > 0 && trimmed.length < 2) {
                        setFieldError('username', '用户名长度不能少于 2 个字符');
                      }
                    }}
                    placeholder="输入你的用户名"
                    autoFocus
                    autoComplete="username"
                    className={cn(
                      'h-11 w-full rounded-lg border bg-[#F1F5F9]/40 px-3.5 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2',
                      effectiveMode === 'register' && 'pr-9',
                      inputToneClass(
                        Boolean(usernameError),
                        effectiveMode === 'register' && usernameStatus === 'available',
                      ),
                    )}
                  />
                  {effectiveMode === 'register' && usernameStatus === 'checking' && (
                    <Loader2
                      aria-hidden="true"
                      className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 animate-spin text-[#64748B]"
                    />
                  )}
                  {effectiveMode === 'register' && usernameStatus === 'available' && !usernameError && (
                    <CheckCircle2
                      aria-hidden="true"
                      className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-[#059669]"
                    />
                  )}
                  {effectiveMode === 'register' && Boolean(usernameError) && (
                    <AlertCircle
                      aria-hidden="true"
                      className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-[#DC2626]"
                    />
                  )}
                </div>
                {usernameError ? (
                  <p id="auth-username-error" role="alert" className="mt-1 text-xs text-[#DC2626]">
                    {usernameError}
                  </p>
                ) : effectiveMode === 'register' && usernameStatus === 'available' ? (
                  <p className="mt-1 text-xs text-[#059669]">该用户名可以使用</p>
                ) : null}
              </div>

              <AnimatePresence initial={false}>
                {effectiveMode === 'register' && (
                  <motion.div
                    key="register-email-group"
                    initial={{ opacity: 0, height: 0 }}
                    animate={{ opacity: 1, height: 'auto' }}
                    exit={{ opacity: 0, height: 0 }}
                    transition={{ duration: 0.18, ease: [0.2, 0, 0, 1] }}
                    className="space-y-4 overflow-hidden"
                  >
                    {/* 邮箱 */}
                    <div>
                      <label
                        htmlFor="auth-email"
                        className="mb-1.5 block text-xs font-medium text-[#0F172A]"
                      >
                        邮箱
                      </label>
                      <div className="relative">
                        <Mail
                          aria-hidden="true"
                          className="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-[#64748B]"
                        />
                        <input
                          id="auth-email"
                          type="email"
                          value={email}
                          aria-invalid={Boolean(emailError)}
                          aria-describedby={emailError ? 'auth-email-error' : undefined}
                          onChange={(e) => {
                            setEmail(e.target.value);
                            setEmailStatus('idle');
                            setFieldError('email', undefined);
                            setFormError(null);
                          }}
                          onBlur={() => void verifyEmailAvailability(email)}
                          placeholder="name@example.com"
                          autoComplete="email"
                          className={cn(
                            'h-11 w-full rounded-lg border bg-[#F1F5F9]/40 pr-9 pl-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2',
                            inputToneClass(Boolean(emailError), emailStatus === 'available'),
                          )}
                        />
                        {emailStatus === 'checking' && (
                          <Loader2
                            aria-hidden="true"
                            className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 animate-spin text-[#64748B]"
                          />
                        )}
                        {emailStatus === 'available' && !emailError && (
                          <CheckCircle2
                            aria-hidden="true"
                            className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-[#059669]"
                          />
                        )}
                        {Boolean(emailError) && (
                          <AlertCircle
                            aria-hidden="true"
                            className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-[#DC2626]"
                          />
                        )}
                      </div>
                      {emailError ? (
                        <p id="auth-email-error" role="alert" className="mt-1 text-xs text-[#DC2626]">
                          {emailError}
                        </p>
                      ) : notice ? (
                        <p role="status" className="mt-1 text-xs text-[#059669]">
                          {notice}
                        </p>
                      ) : null}
                    </div>

                    {/* 邮箱验证码 */}
                    <div>
                      <label
                        htmlFor="auth-email-code"
                        className="mb-1.5 block text-xs font-medium text-[#0F172A]"
                      >
                        邮箱验证码
                      </label>
                      <div className="flex gap-2">
                        <input
                          id="auth-email-code"
                          type="text"
                          inputMode="numeric"
                          value={emailCode}
                          aria-invalid={Boolean(emailCodeError)}
                          aria-describedby={emailCodeError ? 'auth-email-code-error' : undefined}
                          onChange={(e) => {
                            setEmailCode(e.target.value.replace(/\D/g, '').slice(0, 6));
                            setFieldError('emailCode', undefined);
                            setFormError(null);
                          }}
                          placeholder="6 位验证码"
                          maxLength={6}
                          autoComplete="one-time-code"
                          className={cn(
                            'h-11 min-w-0 flex-1 rounded-lg border bg-[#F1F5F9]/40 px-3 font-mono text-sm tracking-widest text-[#0F172A] placeholder:font-sans placeholder:tracking-normal placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2 sm:px-3.5',
                            inputToneClass(Boolean(emailCodeError)),
                          )}
                        />
                        <button
                          type="button"
                          disabled={sendingCode || cooldown > 0 || !email.trim() || emailStatus === 'taken'}
                          onClick={() => void handleSendCode()}
                          className="inline-flex h-11 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-[#CBD5E1] bg-white px-3 text-xs font-medium whitespace-nowrap text-[#1D4ED8] transition-colors hover:border-[#1D4ED8] hover:bg-[#EFF6FF] disabled:cursor-not-allowed disabled:border-[#E2E8F0] disabled:bg-[#F8FAFC] disabled:text-[#94A3B8] sm:px-3.5"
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
                      {emailCodeError && (
                        <p id="auth-email-code-error" role="alert" className="mt-1 text-xs text-[#DC2626]">
                          {emailCodeError}
                        </p>
                      )}
                    </div>
                  </motion.div>
                )}
              </AnimatePresence>

              {/* 密码 */}
              <div>
                <label
                  htmlFor="auth-password"
                  className="mb-1.5 block text-xs font-medium text-[#0F172A]"
                >
                  密码
                </label>
                <div className="relative">
                  <input
                    id="auth-password"
                    type={showPassword ? 'text' : 'password'}
                    value={password}
                    aria-invalid={Boolean(passwordError)}
                    aria-describedby={passwordError ? 'auth-password-error' : undefined}
                    onChange={(e) => {
                      setPassword(e.target.value);
                      setFieldError('password', undefined);
                      setFormError(null);
                    }}
                    onBlur={() => {
                      if (effectiveMode === 'register' && password.length > 0 && password.length < 6) {
                        setFieldError('password', '密码长度不能少于 6 位');
                      }
                    }}
                    placeholder={effectiveMode === 'register' ? '请设置至少 6 位登录密码' : '输入密码'}
                    autoComplete={effectiveMode === 'register' ? 'new-password' : 'current-password'}
                    className={cn(
                      'h-11 w-full rounded-lg border bg-[#F1F5F9]/40 px-3.5 pr-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2',
                      inputToneClass(Boolean(passwordError)),
                    )}
                  />
                  <button
                    type="button"
                    aria-label={showPassword ? '隐藏密码' : '显示密码'}
                    onClick={() => setShowPassword((prev) => !prev)}
                    className="absolute top-1/2 right-2.5 -translate-y-1/2 cursor-pointer text-[#475569] transition-colors hover:text-[#1D4ED8]"
                  >
                    {showPassword ? <EyeOff className="size-4.5" /> : <Eye className="size-4.5" />}
                  </button>
                </div>
                {passwordError && (
                  <p id="auth-password-error" role="alert" className="mt-1 text-xs text-[#DC2626]">
                    {passwordError}
                  </p>
                )}
              </div>

              {/* 确认密码 */}
              <AnimatePresence initial={false}>
                {effectiveMode === 'register' && (
                  <motion.div
                    key="confirm-password"
                    initial={{ opacity: 0, height: 0 }}
                    animate={{ opacity: 1, height: 'auto' }}
                    exit={{ opacity: 0, height: 0 }}
                    transition={{ duration: 0.18, ease: [0.2, 0, 0, 1] }}
                    className="overflow-hidden"
                  >
                    <div>
                      <label
                        htmlFor="auth-confirm-password"
                        className="mb-1.5 block text-xs font-medium text-[#0F172A]"
                      >
                        确认密码
                      </label>
                      <div className="relative">
                        <input
                          id="auth-confirm-password"
                          type={showConfirmPassword ? 'text' : 'password'}
                          value={confirmPassword}
                          aria-invalid={Boolean(confirmPasswordError)}
                          aria-describedby={confirmPasswordError ? 'auth-confirm-password-error' : undefined}
                          onChange={(e) => {
                            setConfirmPassword(e.target.value);
                            setFieldError('confirmPassword', undefined);
                          }}
                          placeholder="请再次输入密码（至少 6 位）"
                          autoComplete="new-password"
                          className={cn(
                            'h-11 w-full rounded-lg border bg-[#F1F5F9]/40 px-3.5 pr-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2',
                            inputToneClass(Boolean(confirmPasswordError)),
                          )}
                        />
                        <button
                          type="button"
                          aria-label={showConfirmPassword ? '隐藏确认密码' : '显示确认密码'}
                          onClick={() => setShowConfirmPassword((prev) => !prev)}
                          className="absolute top-1/2 right-2.5 -translate-y-1/2 cursor-pointer text-[#475569] transition-colors hover:text-[#1D4ED8]"
                        >
                          {showConfirmPassword ? (
                            <EyeOff className="size-4.5" />
                          ) : (
                            <Eye className="size-4.5" />
                          )}
                        </button>
                      </div>
                      {confirmPasswordError && (
                        <p id="auth-confirm-password-error" role="alert" className="mt-1 text-xs text-[#DC2626]">
                          {confirmPasswordError}
                        </p>
                      )}
                    </div>
                  </motion.div>
                )}
              </AnimatePresence>

              {/* 仅展示全局非字段级错误（如登录凭证错误、网络异常、注册已关闭） */}
              <AnimatePresence initial={false}>
                {formError && (
                  <motion.div
                    key="auth-error"
                    role="alert"
                    initial={{ opacity: 0, y: -4 }}
                    animate={{ opacity: 1, y: 0 }}
                    exit={{ opacity: 0, y: -4 }}
                    transition={{ duration: 0.15 }}
                    className="flex items-start gap-2 rounded-xl bg-[#FEE2E2] px-3.5 py-2.5 text-xs leading-relaxed text-[#991B1B]"
                  >
                    <AlertCircle className="mt-0.5 size-4 shrink-0 text-[#DC2626]" />
                    <span>{formError}</span>
                  </motion.div>
                )}
              </AnimatePresence>

              <button
                type="submit"
                disabled={
                  submitting ||
                  passwordMismatch ||
                  (effectiveMode === 'register' && (usernameStatus === 'taken' || emailStatus === 'taken'))
                }
                className="group mt-1 flex h-11 w-full cursor-pointer items-center justify-center gap-2 rounded-full bg-[#1D4ED8] text-[13px] font-medium text-white transition-colors hover:bg-[#2563EB] focus:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30 disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-400"
              >
                {submitting ? (
                  <>
                    <Loader2 className="size-4 animate-spin" />
                    <span>{effectiveMode === 'login' ? '正在验证登录…' : '正在创建账号…'}</span>
                  </>
                ) : (
                  <>
                    <span>{effectiveMode === 'login' ? '下一步' : '创建账号'}</span>
                    <ArrowRight className="size-4 transition-transform duration-150 group-hover:translate-x-0.5" />
                  </>
                )}
              </button>
            </form>
          </div>
        </motion.div>
      </main>

      <footer className="px-4 py-3 text-center text-xs text-[#475569] sm:px-6 sm:py-4 sm:text-[13px]">
        Universal Agent · 安全、私密的个人智能体工作台
      </footer>
    </div>
  );
}
