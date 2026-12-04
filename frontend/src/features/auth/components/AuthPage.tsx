// 登录与注册认证页（桌面分屏、移动端首屏直达表单）。注册要求邮箱与 6 位验证码校验。

import { useEffect, useState, type FormEvent } from 'react';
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
  fetchRegistrationStatus,
  loginAccount,
  registerAccount,
  sendRegisterEmailCode,
} from '../api';
import { useAuthStore } from '../store';

type AuthMode = 'login' | 'register';

const EMAIL_RE = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;

const CAPABILITY_CARDS = [
  { label: '模型编排', value: '按场景自由切换', tone: 'text-[#0F172A]' },
  { label: '知识检索', value: '双路召回可溯源', tone: 'text-[#0F766E]' },
  { label: '数据隐私', value: '独立密钥隔离', tone: 'text-[#1D4ED8]' },
] as const;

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
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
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

  const passwordMismatch =
    effectiveMode === 'register' && confirmPassword.length > 0 && password !== confirmPassword;

  function switchMode(nextMode: AuthMode) {
    if (nextMode === mode) return;
    setMode(nextMode);
    setError(null);
    setNotice(null);
    setConfirmPassword('');
    setEmailCode('');
  }

  async function handleSendCode() {
    setError(null);
    setNotice(null);
    const trimmedEmail = email.trim().toLowerCase();
    if (!EMAIL_RE.test(trimmedEmail)) {
      setError('请先输入正确的邮箱地址');
      return;
    }

    setSendingCode(true);
    try {
      const res = await sendRegisterEmailCode({ email: trimmedEmail });
      setCooldown(res.cooldown_seconds || 60);
      setNotice(`验证码已发送至 ${trimmedEmail}，5 分钟内有效`);
    } catch (err) {
      if (err instanceof ApiError) {
        setError(err.message);
      } else {
        setError('发送验证码失败，请稍后重试');
      }
    } finally {
      setSendingCode(false);
    }
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setError(null);

    const trimmedUsername = username.trim();
    if (trimmedUsername.length < 2) {
      setError('用户名长度不能少于 2 个字符');
      return;
    }
    if (effectiveMode === 'register') {
      const trimmedEmail = email.trim().toLowerCase();
      if (!EMAIL_RE.test(trimmedEmail)) {
        setError('请输入正确的邮箱地址');
        return;
      }
      if (!/^\d{6}$/.test(emailCode.trim())) {
        setError('请输入 6 位数字邮箱验证码');
        return;
      }
      if (password.length < 6) {
        setError('密码长度不能少于 6 位');
        return;
      }
      if (password !== confirmPassword) {
        setError('两次输入的密码不一致，请重新核对');
        return;
      }
    }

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
        setError(err.message);
      } else {
        setError('网络请求失败，请确认后端服务已启动');
      }
    } finally {
      setSubmitting(false);
    }
  }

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

            <form onSubmit={handleSubmit} className="flex flex-col gap-4">
              <div>
                <label
                  htmlFor="auth-username"
                  className="mb-1.5 block text-xs font-medium text-[#0F172A]"
                >
                  用户名
                </label>
                <input
                  id="auth-username"
                  type="text"
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  placeholder="输入你的用户名"
                  required
                  minLength={2}
                  autoFocus
                  autoComplete="username"
                  className="h-11 w-full rounded-lg border border-[#E2E8F0] bg-[#F1F5F9]/40 px-3.5 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
                />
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
                          onChange={(e) => setEmail(e.target.value)}
                          placeholder="name@example.com"
                          required={effectiveMode === 'register'}
                          autoComplete="email"
                          className="h-11 w-full rounded-lg border border-[#E2E8F0] bg-[#F1F5F9]/40 pr-3.5 pl-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
                        />
                      </div>
                    </div>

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
                          onChange={(e) => setEmailCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
                          placeholder="6 位验证码"
                          required={effectiveMode === 'register'}
                          maxLength={6}
                          autoComplete="one-time-code"
                          className="h-11 min-w-0 flex-1 rounded-lg border border-[#E2E8F0] bg-[#F1F5F9]/40 px-3 font-mono text-sm tracking-widest text-[#0F172A] placeholder:font-sans placeholder:tracking-normal placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20 sm:px-3.5"
                        />
                        <button
                          type="button"
                          disabled={sendingCode || cooldown > 0 || !email.trim()}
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
                    </div>
                  </motion.div>
                )}
              </AnimatePresence>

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
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder={effectiveMode === 'register' ? '请设置至少 6 位登录密码' : '输入密码'}
                    required
                    minLength={effectiveMode === 'register' ? 6 : 1}
                    autoComplete={effectiveMode === 'register' ? 'new-password' : 'current-password'}
                    className="h-11 w-full rounded-lg border border-[#E2E8F0] bg-[#F1F5F9]/40 px-3.5 pr-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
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
              </div>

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
                          onChange={(e) => setConfirmPassword(e.target.value)}
                          placeholder="请再次输入密码（至少 6 位）"
                          required={effectiveMode === 'register'}
                          minLength={6}
                          autoComplete="new-password"
                          className={cn(
                            'h-11 w-full rounded-lg border bg-[#F1F5F9]/40 px-3.5 pr-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2',
                            passwordMismatch
                              ? 'border-[#DC2626] focus:border-[#DC2626] focus:ring-[#DC2626]/20'
                              : 'border-[#E2E8F0] focus:border-[#1D4ED8] focus:ring-[#1D4ED8]/20',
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
                      {passwordMismatch && (
                        <p className="mt-1.5 text-xs text-[#DC2626]">两次输入的密码不一致</p>
                      )}
                    </div>
                  </motion.div>
                )}
              </AnimatePresence>

              <AnimatePresence initial={false}>
                {notice && !error && (
                  <motion.div
                    key="auth-notice"
                    role="status"
                    initial={{ opacity: 0, y: -4 }}
                    animate={{ opacity: 1, y: 0 }}
                    exit={{ opacity: 0, y: -4 }}
                    transition={{ duration: 0.15 }}
                    className="flex items-start gap-2 rounded-xl bg-[#ECFDF5] px-3.5 py-2.5 text-xs leading-relaxed text-[#065F46]"
                  >
                    <CheckCircle2 className="mt-0.5 size-4 shrink-0 text-[#059669]" />
                    <span>{notice}</span>
                  </motion.div>
                )}
              </AnimatePresence>

              <AnimatePresence initial={false}>
                {error && (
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
                    <span>{error}</span>
                  </motion.div>
                )}
              </AnimatePresence>

              <button
                type="submit"
                disabled={submitting || passwordMismatch}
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
