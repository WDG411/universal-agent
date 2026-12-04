// 登录与注册认证页（参考 Linear / Clerk 极简建筑感分屏设计）。提交失败时保留输入并给出可读提示。

import { useState, type FormEvent } from 'react';
import {
  AlertCircle,
  ArrowRight,
  Database,
  Eye,
  EyeOff,
  GitBranch,
  KeyRound,
  Loader2,
  Lock,
  ShieldCheck,
  User,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { ApiError } from '@/shared/api/http';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import { loginAccount, registerAccount } from '../api';
import { useAuthStore } from '../store';

type AuthMode = 'login' | 'register';

const HIGHLIGHTS = [
  {
    icon: GitBranch,
    title: 'LangGraph 多职责模型编排',
    description: '路由、对话、工具调用与回复复核按职责独立绑定模型，支持中断挂起与检查点无损恢复。',
  },
  {
    icon: Database,
    title: '混合父块知识检索',
    description: 'Dense 向量与 BM25 双路召回，支持 MinerU 富格式解析与可核验父块原文回溯。',
  },
  {
    icon: KeyRound,
    title: '多租户自带凭证隔离',
    description: '各账号独立配置模型 API Key 与个人 MinerU Token，使用独立密钥加密存库，彼此完全隔离。',
  },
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
    <div className="grid min-h-full w-full grid-cols-1 bg-[#f8fafc] lg:grid-cols-2">
      {/* 左侧浅色建筑感产品说明面板（桌面端展示，克制留白、无霓虹装饰） */}
      <section
        className="relative hidden flex-col justify-between border-r border-slate-200/85 bg-[#f8fafc] px-12 py-10 lg:flex xl:px-16 xl:py-12"
        style={{
          backgroundImage: 'radial-gradient(circle at 1px 1px, rgba(148,163,184,0.22) 1px, transparent 0)',
          backgroundSize: '24px 24px',
        }}
      >
        <div className="flex items-center gap-2.5">
          <BrandLogo size="sm" />
          <span className="text-[15px] font-semibold tracking-tight text-slate-950">
            Learn Agent
          </span>
          <span className="rounded-md border border-slate-200/90 bg-white px-1.5 py-0.5 font-mono text-[10px] font-medium text-slate-500">
            Workbench
          </span>
        </div>

        <div className="my-auto max-w-lg py-10">
          <h2 className="text-[32px] leading-[1.2] font-bold tracking-tight text-slate-950 xl:text-[36px]">
            面向多模型与知识库的
            <br />
            智能体协作工作台
          </h2>
          <p className="mt-4 text-[15px] leading-relaxed text-slate-600">
            统一管理多平台模型、私有知识库与语音交互，将每一次路由决策、工具检索与流式输出清晰呈现。
          </p>

          <div className="mt-10 divide-y divide-slate-200/80 border-t border-b border-slate-200/80">
            {HIGHLIGHTS.map(({ icon: Icon, title, description }) => (
              <div key={title} className="flex items-start gap-3.5 py-4">
                <span className="mt-0.5 grid size-8 shrink-0 place-items-center rounded-lg border border-slate-200/90 bg-white text-slate-700 shadow-[0_1px_2px_rgba(15,23,42,0.04)]">
                  <Icon className="size-4" />
                </span>
                <div className="min-w-0">
                  <h3 className="text-sm font-semibold text-slate-900">{title}</h3>
                  <p className="mt-0.5 text-xs leading-relaxed text-slate-500">{description}</p>
                </div>
              </div>
            ))}
          </div>
        </div>

        <div className="flex items-center justify-between text-xs text-slate-400">
          <span className="font-mono">FastAPI · LangGraph · PostgreSQL · Milvus · Redis</span>
        </div>
      </section>

      {/* 右侧极简居中认证表单区 */}
      <section className="flex min-h-full flex-col justify-between bg-[#f8fafc] px-5 py-8 sm:px-10 lg:bg-white lg:px-14">
        <header className="flex items-center justify-between lg:justify-end">
          <div className="flex items-center gap-2.5 lg:hidden">
            <BrandLogo size="sm" />
            <span className="text-sm font-semibold tracking-tight text-slate-950">Learn Agent</span>
          </div>
          <span className="inline-flex items-center gap-1.5 text-xs text-slate-500">
            <span className="size-1.5 rounded-full bg-emerald-500" />
            安全会话连接
          </span>
        </header>

        <main className="mx-auto my-auto w-full max-w-[380px] py-8">
          <motion.div
            initial={{ opacity: 0, y: 8 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.24, ease: [0.16, 1, 0.3, 1] }}
            className="rounded-2xl border border-slate-200/90 bg-white p-7 shadow-[0_8px_30px_rgba(15,23,42,0.05)] sm:p-8 lg:rounded-none lg:border-0 lg:bg-transparent lg:p-0 lg:shadow-none"
          >
            <div className="mb-7">
              <h1 className="text-2xl font-bold tracking-tight text-slate-950">
                {mode === 'login' ? '登录到 Learn Agent' : '创建工作台账号'}
              </h1>
              <p className="mt-1.5 text-sm text-slate-500">
                {mode === 'login'
                  ? '输入账号与密码以继续访问你的工作台'
                  : '创建完成后将自动登录进入个人工作台'}
              </p>
            </div>

            {/* 精简分段切换器 */}
            <div
              role="tablist"
              aria-label="认证模式切换"
              className="mb-6 grid grid-cols-2 rounded-lg border border-slate-200/80 bg-slate-100/75 p-0.5 text-xs font-medium"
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
                      'relative cursor-pointer rounded-md py-2 transition-colors',
                      active ? 'text-slate-950' : 'text-slate-500 hover:text-slate-800',
                    )}
                  >
                    {active && (
                      <motion.span
                        layoutId="auth-mode-indicator"
                        transition={{ type: 'spring', stiffness: 480, damping: 36 }}
                        className="absolute inset-0 rounded-md bg-white shadow-[0_1px_2px_rgba(15,23,42,0.08)]"
                      />
                    )}
                    <span className="relative z-10">
                      {item === 'login' ? '账号登录' : '注册新账号'}
                    </span>
                  </button>
                );
              })}
            </div>

            <form onSubmit={handleSubmit} className="space-y-4">
              <div>
                <label
                  htmlFor="auth-username"
                  className="mb-1.5 block text-xs font-medium text-slate-700"
                >
                  用户名
                </label>
                <div className="relative">
                  <User
                    aria-hidden="true"
                    className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-slate-400"
                  />
                  <Input
                    id="auth-username"
                    value={username}
                    onChange={(e) => setUsername(e.target.value)}
                    placeholder="请输入用户名（至少 2 个字符）"
                    required
                    minLength={2}
                    autoFocus
                    autoComplete="username"
                    className="h-10 rounded-lg border-slate-200/90 pl-9.5 text-sm focus:border-slate-900 focus:ring-slate-900/10"
                  />
                </div>
              </div>

              <div>
                <label
                  htmlFor="auth-password"
                  className="mb-1.5 block text-xs font-medium text-slate-700"
                >
                  密码
                </label>
                <div className="relative">
                  <Lock
                    aria-hidden="true"
                    className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-slate-400"
                  />
                  <Input
                    id="auth-password"
                    type={showPassword ? 'text' : 'password'}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder={mode === 'register' ? '请设置至少 6 位登录密码' : '请输入登录密码'}
                    required
                    minLength={mode === 'register' ? 6 : 1}
                    autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
                    className="h-10 rounded-lg border-slate-200/90 pr-10 pl-9.5 text-sm focus:border-slate-900 focus:ring-slate-900/10"
                  />
                  <button
                    type="button"
                    aria-label={showPassword ? '隐藏密码' : '显示密码'}
                    onClick={() => setShowPassword((prev) => !prev)}
                    className="absolute top-1/2 right-2 -translate-y-1/2 cursor-pointer rounded-md p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700"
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
                    transition={{ duration: 0.18, ease: [0.16, 1, 0.3, 1] }}
                    className="overflow-hidden"
                  >
                    <div className="pt-0.5">
                      <label
                        htmlFor="auth-confirm-password"
                        className="mb-1.5 block text-xs font-medium text-slate-700"
                      >
                        确认密码
                      </label>
                      <div className="relative">
                        <ShieldCheck
                          aria-hidden="true"
                          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-slate-400"
                        />
                        <Input
                          id="auth-confirm-password"
                          type={showConfirmPassword ? 'text' : 'password'}
                          value={confirmPassword}
                          onChange={(e) => setConfirmPassword(e.target.value)}
                          placeholder="请再次输入密码"
                          required={mode === 'register'}
                          minLength={6}
                          autoComplete="new-password"
                          className={cn(
                            'h-10 rounded-lg border-slate-200/90 pr-10 pl-9.5 text-sm focus:border-slate-900 focus:ring-slate-900/10',
                            passwordMismatch &&
                              'border-rose-300 focus:border-rose-500 focus:ring-rose-500/15',
                          )}
                        />
                        <button
                          type="button"
                          aria-label={showConfirmPassword ? '隐藏确认密码' : '显示确认密码'}
                          onClick={() => setShowConfirmPassword((prev) => !prev)}
                          className="absolute top-1/2 right-2 -translate-y-1/2 cursor-pointer rounded-md p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700"
                        >
                          {showConfirmPassword ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                        </button>
                      </div>
                      {passwordMismatch && (
                        <p className="mt-1.5 text-xs text-rose-600">两次输入的密码不一致</p>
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
                    className="flex items-start gap-2 rounded-lg border border-rose-200/90 bg-rose-50/90 px-3 py-2.5 text-xs leading-relaxed text-rose-700"
                  >
                    <AlertCircle className="mt-0.5 size-4 shrink-0 text-rose-500" />
                    <span>{error}</span>
                  </motion.div>
                )}
              </AnimatePresence>

              <button
                type="submit"
                disabled={submitting || passwordMismatch}
                className="group mt-2 flex h-10 w-full cursor-pointer items-center justify-center gap-2 rounded-lg bg-slate-950 px-4 text-sm font-medium text-white transition-colors hover:bg-slate-800 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-slate-900/30 disabled:cursor-not-allowed disabled:opacity-50"
              >
                {submitting ? (
                  <>
                    <Loader2 className="size-4 animate-spin" />
                    <span>{mode === 'login' ? '正在登录…' : '正在创建账号…'}</span>
                  </>
                ) : (
                  <>
                    <span>{mode === 'login' ? '继续登录' : '创建并进入工作台'}</span>
                    <ArrowRight className="size-4 transition-transform duration-150 group-hover:translate-x-0.5" />
                  </>
                )}
              </button>
            </form>

            <div className="mt-6 border-t border-slate-100 pt-5 text-center text-xs text-slate-500">
              {mode === 'login' ? (
                <>
                  还没有工作台账号？
                  <button
                    type="button"
                    onClick={() => switchMode('register')}
                    className="ml-1 cursor-pointer font-semibold text-slate-900 underline-offset-4 hover:underline"
                  >
                    立即注册
                  </button>
                </>
              ) : (
                <>
                  已经有账号了？
                  <button
                    type="button"
                    onClick={() => switchMode('login')}
                    className="ml-1 cursor-pointer font-semibold text-slate-900 underline-offset-4 hover:underline"
                  >
                    返回登录
                  </button>
                </>
              )}
            </div>
          </motion.div>
        </main>

        <footer className="text-center text-xs text-slate-400">
          Learn Agent Workbench
        </footer>
      </section>
    </div>
  );
}
