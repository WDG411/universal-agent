// 登录与注册认证页（对齐 Stitch 亮色控制台矩阵设计）。提交失败时保留输入并给出可读提示。

import { useState, type FormEvent } from 'react';
import {
  AlertCircle,
  ArrowRight,
  Database,
  Eye,
  EyeOff,
  GitBranch,
  Loader2,
  ShieldCheck,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { ApiError } from '@/shared/api/http';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { cn } from '@/shared/lib/cn';
import { loginAccount, registerAccount } from '../api';
import { useAuthStore } from '../store';

type AuthMode = 'login' | 'register';

const CAPABILITY_CARDS = [
  { label: '模型编排', value: '按场景自由切换', tone: 'text-[#0F172A]' },
  { label: '知识检索', value: '双路召回可溯源', tone: 'text-[#0F766E]' },
  { label: '数据隐私', value: '独立密钥隔离', tone: 'text-[#1D4ED8]' },
] as const;

export function AuthPage() {
  const [mode, setMode] = useState<AuthMode>('login');
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [showConfirmPassword, setShowConfirmPassword] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const setSession = useAuthStore((state) => state.setSession);

  const passwordMismatch =
    mode === 'register' && confirmPassword.length > 0 && password !== confirmPassword;

  function switchMode(nextMode: AuthMode) {
    if (nextMode === mode) return;
    setMode(nextMode);
    setError(null);
    setConfirmPassword('');
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setError(null);

    const trimmedUsername = username.trim();
    if (trimmedUsername.length < 2) {
      setError('用户名长度不能少于 2 个字符');
      return;
    }
    if (mode === 'register') {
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
      if (mode === 'register') {
        await registerAccount({ username: trimmedUsername, password });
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
      <header className="flex h-14 w-full shrink-0 items-center justify-between border-b border-[#E2E8F0]/75 bg-white/80 px-6 backdrop-blur-md lg:px-12">
        <div className="flex items-center gap-2.5">
          <BrandLogo size="xs" />
          <span className="font-headline text-[15px] font-semibold tracking-tight text-[#0F172A]">
            Learn Agent
          </span>
        </div>
        <span className="inline-flex items-center gap-1.5 text-xs font-medium text-[#475569]">
          <span className="size-1.5 rounded-full bg-[#059669]" />
          安全会话连接
        </span>
      </header>

      {/* 居中分屏矩阵卡片 */}
      <main className="flex flex-1 items-center justify-center px-4 py-10 sm:px-8">
        <motion.div
          initial={{ opacity: 0, y: 10 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.28, ease: [0.2, 0, 0, 1] }}
          className="grid w-full max-w-5xl grid-cols-1 overflow-hidden rounded-2xl border border-[#E2E8F0] bg-white shadow-[0_20px_60px_rgba(15,23,42,0.06)] lg:grid-cols-12"
        >
          {/* 左侧：产品展示矩阵 (7 cols) */}
          <div className="flex flex-col justify-between border-b border-[#E2E8F0] bg-[#F1F5F9]/55 p-6 sm:p-8 lg:col-span-7 lg:border-r lg:border-b-0">
            <div className="overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
              {/* 矢量工作台示意图（免外链、高清自适应） */}
              <div className="relative bg-gradient-to-br from-[#F8FAFC] via-[#EFF6FF]/60 to-[#CCFBF1]/35 p-6">
                <div className="space-y-3">
                  <div className="flex items-center justify-between rounded-xl border border-[#E2E8F0] bg-white/95 px-4 py-3 shadow-[0_2px_10px_rgba(15,23,42,0.04)]">
                    <div className="flex items-center gap-3">
                      <span className="grid size-8 place-items-center rounded-lg bg-[#DBEAFE] text-[#1D4ED8]">
                        <GitBranch className="size-4" />
                      </span>
                      <div>
                        <p className="text-xs font-semibold text-[#0F172A]">LangGraph 多职责路由编排</p>
                        <p className="font-mono text-[11px] text-[#475569]">route_node → normal.model → review_node</p>
                      </div>
                    </div>
                    <span className="rounded-full bg-[#DBEAFE] px-2.5 py-0.5 font-mono text-[10px] font-medium text-[#1D4ED8]">
                      orchestrator-3
                    </span>
                  </div>

                  <div className="flex items-center justify-between rounded-xl border border-[#E2E8F0] bg-white/95 px-4 py-3 shadow-[0_2px_10px_rgba(15,23,42,0.04)]">
                    <div className="flex items-center gap-3">
                      <span className="grid size-8 place-items-center rounded-lg bg-[#CCFBF1] text-[#0F766E]">
                        <Database className="size-4" />
                      </span>
                      <div>
                        <p className="text-xs font-semibold text-[#0F172A]">父子分块混合检索与精排</p>
                        <p className="font-mono text-[11px] text-[#475569]">Dense + BM25 · MinerU OCR · Milvus</p>
                      </div>
                    </div>
                    <span className="rounded-full bg-[#CCFBF1] px-2.5 py-0.5 font-mono text-[10px] font-medium text-[#115E59]">
                      Hybrid RAG
                    </span>
                  </div>

                  <div className="flex items-center justify-between rounded-xl border border-[#E2E8F0] bg-white/95 px-4 py-3 shadow-[0_2px_10px_rgba(15,23,42,0.04)]">
                    <div className="flex items-center gap-3">
                      <span className="grid size-8 place-items-center rounded-lg bg-[#EEF2FF] text-[#4338CA]">
                        <ShieldCheck className="size-4" />
                      </span>
                      <div>
                        <p className="text-xs font-semibold text-[#0F172A]">检查点挂起与人工确认恢复</p>
                        <p className="font-mono text-[11px] text-[#475569]">PostgreSQL Checkpointer · Redis Lock</p>
                      </div>
                    </div>
                    <span className="rounded-full bg-[#F1F5F9] px-2.5 py-0.5 font-mono text-[10px] font-medium text-[#475569]">
                      HITL Ready
                    </span>
                  </div>
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[#E2E8F0] bg-white px-5 py-3.5">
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
                  className="rounded-xl border border-[#E2E8F0] bg-white p-3.5"
                >
                  <div className="text-[11px] font-medium text-[#475569]">{card.label}</div>
                  <div className={cn('mt-1 text-xs font-semibold', card.tone)}>{card.value}</div>
                </div>
              ))}
            </div>
          </div>

          {/* 右侧：登录 / 创建账号表单 (5 cols) */}
          <div className="flex flex-col justify-center bg-white p-6 sm:p-10 lg:col-span-5">
            <div className="mb-6">
              <h1 className="font-headline text-2xl font-semibold tracking-tight text-[#0F172A]">
                {mode === 'login' ? '登录 Learn Agent' : '创建 Learn Agent 账号'}
              </h1>
              <p className="mt-1.5 text-[13px] text-[#475569]">
                {mode === 'login'
                  ? '使用你的账号继续访问个人工作台'
                  : '注册后即可管理你的模型配置与私有文档'}
              </p>
            </div>

            {/* 滑动胶囊 Tab 切换 */}
            <div
              role="tablist"
              aria-label="认证模式切换"
              className="relative mb-6 grid grid-cols-2 gap-1 rounded-full bg-[#F1F5F9] p-1"
            >
              {(['login', 'register'] as const).map((item) => {
                const active = mode === item;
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
                  placeholder="输入你的用户名（至少 2 个字符）"
                  required
                  minLength={2}
                  autoFocus
                  autoComplete="username"
                  className="h-11 w-full rounded-xl border border-[#E2E8F0] bg-[#F1F5F9]/45 px-3.5 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
                />
              </div>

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
                    placeholder={mode === 'register' ? '请设置至少 6 位登录密码' : '输入密码'}
                    required
                    minLength={mode === 'register' ? 6 : 1}
                    autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
                    className="h-11 w-full rounded-xl border border-[#E2E8F0] bg-[#F1F5F9]/45 px-3.5 pr-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
                  />
                  <button
                    type="button"
                    aria-label={showPassword ? '隐藏密码' : '显示密码'}
                    onClick={() => setShowPassword((prev) => !prev)}
                    className="absolute top-1/2 right-2.5 -translate-y-1/2 cursor-pointer rounded-full p-1.5 text-[#475569] transition-colors hover:bg-[#F1F5F9] hover:text-[#1D4ED8]"
                  >
                    {showPassword ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                  </button>
                </div>
              </div>

              <AnimatePresence initial={false}>
                {mode === 'register' && (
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
                          required={mode === 'register'}
                          minLength={6}
                          autoComplete="new-password"
                          className={cn(
                            'h-11 w-full rounded-xl border bg-[#F1F5F9]/45 px-3.5 pr-10 text-sm text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:bg-white focus:outline-none focus:ring-2',
                            passwordMismatch
                              ? 'border-[#DC2626] focus:border-[#DC2626] focus:ring-[#DC2626]/20'
                              : 'border-[#E2E8F0] focus:border-[#1D4ED8] focus:ring-[#1D4ED8]/20',
                          )}
                        />
                        <button
                          type="button"
                          aria-label={showConfirmPassword ? '隐藏确认密码' : '显示确认密码'}
                          onClick={() => setShowConfirmPassword((prev) => !prev)}
                          className="absolute top-1/2 right-2.5 -translate-y-1/2 cursor-pointer rounded-full p-1.5 text-[#475569] transition-colors hover:bg-[#F1F5F9] hover:text-[#1D4ED8]"
                        >
                          {showConfirmPassword ? (
                            <EyeOff className="size-4" />
                          ) : (
                            <Eye className="size-4" />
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
                className="group mt-2 flex h-11 w-full cursor-pointer items-center justify-center gap-2 rounded-full bg-[#1D4ED8] text-[13px] font-medium text-white transition-colors duration-150 hover:bg-[#2563EB] focus:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30 disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-400"
              >
                {submitting ? (
                  <>
                    <Loader2 className="size-4 animate-spin" />
                    <span>{mode === 'login' ? '正在验证登录…' : '正在创建账号…'}</span>
                  </>
                ) : (
                  <>
                    <span>{mode === 'login' ? '登录并进入' : '创建账号'}</span>
                    <ArrowRight className="size-4 transition-transform duration-150 group-hover:translate-x-0.5" />
                  </>
                )}
              </button>
            </form>
          </div>
        </motion.div>
      </main>

      <footer className="px-6 py-4 text-center text-[13px] text-[#475569]">
        Learn Agent · 安全、私密的个人智能体工作台
      </footer>
    </div>
  );
}
