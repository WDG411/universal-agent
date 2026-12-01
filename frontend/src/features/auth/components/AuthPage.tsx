// 登录与注册共享分屏认证页（参考 Vben Admin 分屏范式）。提交失败时保留输入并给出可读提示。

import { useState, type FormEvent } from 'react';
import {
  AlertCircle,
  ArrowRight,
  CheckCircle2,
  Database,
  Eye,
  EyeOff,
  GitBranch,
  Layers,
  Loader2,
  Lock,
  ShieldCheck,
  User,
} from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { ApiError } from '@/shared/api/http';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import { loginAccount, registerAccount } from '../api';
import { useAuthStore } from '../store';

type AuthMode = 'login' | 'register';

const PIPELINE_STEPS = [
  {
    icon: GitBranch,
    badge: 'route_node',
    title: '意图路由与多职责编排',
    description: '自动分流闲聊与工具工作流，首轮对话同步拟定会话标题',
    tone: 'border-blue-400/25 bg-blue-500/15 text-blue-300',
  },
  {
    icon: Database,
    badge: 'Hybrid RAG',
    title: '父子分块混合检索与精排',
    description: 'Dense + 中文 BM25 双路召回，命中父块原文附带可核验来源',
    tone: 'border-indigo-400/25 bg-indigo-500/15 text-indigo-300',
  },
  {
    icon: ShieldCheck,
    badge: 'HITL Checkpoint',
    title: '持久化检查点与人工介入',
    description: '关键节点自主挂起等待审批或补充信息，刷新页面无损恢复',
    tone: 'border-cyan-400/25 bg-cyan-500/15 text-cyan-300',
  },
] as const;

const CAPABILITY_TAGS = [
  { icon: Layers, label: '多模型职责配置' },
  { icon: Database, label: 'Milvus 3.0 混合召回' },
  { icon: CheckCircle2, label: 'SSE 全链路过程诊断' },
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

  // 阻止浏览器原生导航。注册成功后复用登录请求获取会话令牌。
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
      // 将令牌和已核验用户写入会话，由认证路由切换页面。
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
    <div className="grid min-h-full w-full grid-cols-1 lg:grid-cols-[1.15fr_0.85fr] xl:grid-cols-[1.2fr_0.8fr]">
      {/* 左侧品牌与产品能力展示画布（桌面端展示，参考 Vben Admin 分屏层次） */}
      <section className="auth-showcase-bg relative hidden flex-col justify-between overflow-hidden px-10 py-9 text-white lg:flex xl:px-14 xl:py-11">
        <div className="auth-grid-overlay pointer-events-none absolute inset-0" />
        <div className="pointer-events-none absolute -top-24 -left-24 h-80 w-80 rounded-full bg-blue-600/25 blur-3xl" />
        <div className="pointer-events-none absolute -right-24 bottom-12 h-72 w-72 rounded-full bg-indigo-500/20 blur-3xl" />

        {/* 顶部品牌标识 */}
        <div className="relative z-10 flex items-center justify-between">
          <div className="flex items-center gap-3">
            <BrandLogo size="md" />
            <div>
              <div className="flex items-center gap-2">
                <span className="text-base font-semibold tracking-tight text-white">
                  Learn Agent
                </span>
                <span className="rounded-full border border-white/15 bg-white/8 px-2 py-0.5 text-[10px] font-medium tracking-wide text-blue-200">
                  Workbench
                </span>
              </div>
              <p className="text-[11px] text-slate-400">
                Full-Stack Agent Orchestration &amp; RAG Platform
              </p>
            </div>
          </div>
        </div>

        {/* 中央悬浮架构预览卡片 */}
        <motion.div
          initial={{ opacity: 0, y: 18 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.5, ease: [0.16, 1, 0.3, 1] }}
          className="relative z-10 mx-auto my-8 w-full max-w-[492px]"
        >
          <div className="animate-float-slow rounded-3xl border border-white/12 bg-slate-900/55 p-6 shadow-[0_28px_80px_rgba(2,6,23,0.6)] backdrop-blur-xl">
            <div className="mb-5 flex items-center justify-between border-b border-white/10 pb-3.5">
              <div className="flex items-center gap-2">
                <span className="h-2.5 w-2.5 rounded-full bg-rose-400/80" />
                <span className="h-2.5 w-2.5 rounded-full bg-amber-400/80" />
                <span className="h-2.5 w-2.5 rounded-full bg-emerald-400/80" />
                <span className="ml-2 font-mono text-[11px] text-slate-400">
                  orchestrator.graph
                </span>
              </div>
              <span className="inline-flex items-center gap-1.5 rounded-full border border-emerald-400/25 bg-emerald-500/12 px-2.5 py-0.5 text-[11px] font-medium text-emerald-300">
                <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-emerald-400" />
                Checkpoint Ready
              </span>
            </div>

            <div className="space-y-3">
              {PIPELINE_STEPS.map((step, index) => {
                const Icon = step.icon;
                return (
                  <div
                    key={step.badge}
                    className="relative flex items-start gap-3.5 rounded-2xl border border-white/8 bg-white/[0.035] p-3.5 transition-colors hover:border-white/15 hover:bg-white/[0.055]"
                  >
                    <div
                      className={cn(
                        'flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border',
                        step.tone,
                      )}
                    >
                      <Icon className="h-4 w-4" />
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center justify-between gap-2">
                        <span className="text-[13px] font-medium text-white">
                          {step.title}
                        </span>
                        <span className="shrink-0 rounded-md bg-white/8 px-1.5 py-0.5 font-mono text-[10px] text-slate-300">
                          {step.badge}
                        </span>
                      </div>
                      <p className="mt-1 text-xs leading-relaxed text-slate-400">
                        {step.description}
                      </p>
                    </div>
                    {index < PIPELINE_STEPS.length - 1 && (
                      <span
                        aria-hidden="true"
                        className="pointer-events-none absolute -bottom-3 left-[31px] h-3 w-px bg-gradient-to-b from-white/25 to-white/5"
                      />
                    )}
                  </div>
                );
              })}
            </div>

            <div className="mt-4 flex items-center justify-between rounded-xl border border-white/8 bg-slate-950/55 px-3.5 py-2.5 text-[11px]">
              <div className="flex items-center gap-2 text-slate-300">
                <span className="rounded bg-blue-500/20 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-blue-300">
                  [1]
                </span>
                <span className="truncate font-mono text-slate-300">
                  docs/architecture.md
                </span>
              </div>
              <span className="shrink-0 text-emerald-300/90">来源已核验</span>
            </div>
          </div>
        </motion.div>

        {/* 底部核心标语与能力胶囊 */}
        <div className="relative z-10 space-y-4">
          <div>
            <h2 className="text-2xl font-semibold tracking-tight text-white xl:text-[26px]">
              开箱即用的智能体协作工作台
            </h2>
            <p className="mt-2 max-w-lg text-sm leading-relaxed text-slate-300/85">
              将自动意图路由、父子分块知识检索、人工介入检查点与全链路事件诊断融为一体，让每次推理透明可控。
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {CAPABILITY_TAGS.map(({ icon: Icon, label }) => (
              <span
                key={label}
                className="inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.06] px-3 py-1 text-xs text-slate-200/90 backdrop-blur-sm"
              >
                <Icon className="h-3.5 w-3.5 text-blue-300" />
                {label}
              </span>
            ))}
          </div>
        </div>
      </section>

      {/* 右侧高留白认证表单区 */}
      <section className="relative flex min-h-full flex-col justify-between overflow-hidden bg-[#f8fafc] px-5 py-7 sm:px-10 lg:bg-white lg:px-12 xl:px-16">
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -top-28 -right-28 h-72 w-72 rounded-full bg-blue-100/55 blur-3xl"
        />

        {/* 顶部栏：移动端展示品牌，桌面端保持极简安全提示 */}
        <header className="relative z-10 flex items-center justify-between">
          <div className="flex items-center gap-2.5 lg:invisible">
            <BrandLogo size="sm" />
            <span className="text-sm font-semibold tracking-tight text-slate-900">
              Learn Agent
            </span>
          </div>
          <div className="inline-flex items-center gap-1.5 rounded-full border border-slate-200/80 bg-white/90 px-3 py-1 text-[11px] font-medium text-slate-500 shadow-[0_1px_2px_rgba(15,23,42,0.03)]">
            <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
            JWT 安全会话
          </div>
        </header>

        {/* 认证核心区域 */}
        <main className="relative z-10 mx-auto my-auto w-full max-w-[400px] py-8">
          <motion.div
            initial={{ opacity: 0, y: 12 }}
            animate={{ opacity: 1, y: 0 }}
            transition={{ duration: 0.32, ease: [0.16, 1, 0.3, 1] }}
            className="rounded-3xl border border-slate-200/85 bg-white p-7 shadow-[0_16px_48px_rgba(15,23,42,0.07)] sm:p-8 lg:rounded-none lg:border-0 lg:bg-transparent lg:p-0 lg:shadow-none"
          >
            <div className="mb-7">
              <p className="text-xs font-semibold tracking-wider text-blue-600 uppercase">
                {mode === 'login' ? 'Sign In' : 'Get Started'}
              </p>
              <h1 className="mt-1.5 text-[26px] font-bold tracking-tight text-slate-950">
                {mode === 'login' ? '欢迎回来' : '创建工作台账号'}
              </h1>
              <p className="mt-1.5 text-[13px] leading-relaxed text-slate-500">
                {mode === 'login'
                  ? '输入您的账号信息以继续进入智能体协作空间'
                  : '填写用户名与密码，创建完成后将自动登录进入工作台'}
              </p>
            </div>

            {/* 带弹簧滑块的登录 / 注册模式切换 */}
            <div
              role="tablist"
              aria-label="认证模式切换"
              className="mb-6 grid grid-cols-2 rounded-xl bg-slate-100/95 p-1 text-xs font-medium"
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
                      'relative rounded-lg py-2 transition-colors cursor-pointer',
                      active ? 'text-slate-950' : 'text-slate-500 hover:text-slate-800',
                    )}
                  >
                    {active && (
                      <motion.span
                        layoutId="auth-mode-indicator"
                        transition={{ type: 'spring', stiffness: 460, damping: 34 }}
                        className="absolute inset-0 rounded-lg bg-white shadow-[0_1px_3px_rgba(15,23,42,0.08)]"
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
                    className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-slate-400"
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
                    className="h-11 rounded-xl pl-10"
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
                    className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-slate-400"
                  />
                  <Input
                    id="auth-password"
                    type={showPassword ? 'text' : 'password'}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder={mode === 'register' ? '请设置至少 6 位登录密码' : '请输入密码'}
                    required
                    minLength={mode === 'register' ? 6 : 1}
                    autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
                    className="h-11 rounded-xl pr-10 pl-10"
                  />
                  <button
                    type="button"
                    aria-label={showPassword ? '隐藏密码' : '显示密码'}
                    onClick={() => setShowPassword((prev) => !prev)}
                    className="absolute top-1/2 right-2.5 -translate-y-1/2 rounded-lg p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700 cursor-pointer"
                  >
                    {showPassword ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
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
                    transition={{ duration: 0.2, ease: [0.16, 1, 0.3, 1] }}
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
                          className="pointer-events-none absolute top-1/2 left-3.5 h-4 w-4 -translate-y-1/2 text-slate-400"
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
                            'h-11 rounded-xl pr-10 pl-10',
                            passwordMismatch &&
                              'border-red-300 focus:border-red-500 focus:ring-red-500/15',
                          )}
                        />
                        <button
                          type="button"
                          aria-label={showConfirmPassword ? '隐藏确认密码' : '显示确认密码'}
                          onClick={() => setShowConfirmPassword((prev) => !prev)}
                          className="absolute top-1/2 right-2.5 -translate-y-1/2 rounded-lg p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700 cursor-pointer"
                        >
                          {showConfirmPassword ? (
                            <EyeOff className="h-4 w-4" />
                          ) : (
                            <Eye className="h-4 w-4" />
                          )}
                        </button>
                      </div>
                      {passwordMismatch && (
                        <p className="mt-1.5 text-xs text-red-600">两次输入的密码不一致</p>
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
                    transition={{ duration: 0.16 }}
                    className="flex items-start gap-2.5 rounded-xl border border-red-200/90 bg-red-50/85 px-3.5 py-2.5 text-xs leading-relaxed text-red-700"
                  >
                    <AlertCircle className="mt-0.5 h-4 w-4 shrink-0 text-red-500" />
                    <span>{error}</span>
                  </motion.div>
                )}
              </AnimatePresence>

              <Button
                type="submit"
                variant="brand"
                size="lg"
                className="group mt-2 w-full"
                disabled={submitting || passwordMismatch}
              >
                {submitting ? (
                  <>
                    <Loader2 className="h-4 w-4 animate-spin" />
                    <span>{mode === 'login' ? '正在验证登录...' : '正在创建账号...'}</span>
                  </>
                ) : (
                  <>
                    <span>{mode === 'login' ? '登录并进入工作台' : '创建账号并进入'}</span>
                    <ArrowRight className="h-4 w-4 transition-transform duration-150 group-hover:translate-x-0.5" />
                  </>
                )}
              </Button>
            </form>

            <div className="mt-6 border-t border-slate-100 pt-5 text-center text-xs text-slate-500">
              {mode === 'login' ? (
                <>
                  还没有工作台账号？
                  <button
                    type="button"
                    onClick={() => switchMode('register')}
                    className="ml-1 font-semibold text-blue-600 transition-colors hover:text-blue-700 cursor-pointer"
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
                    className="ml-1 font-semibold text-blue-600 transition-colors hover:text-blue-700 cursor-pointer"
                  >
                    返回登录
                  </button>
                </>
              )}
            </div>
          </motion.div>
        </main>

        {/* 底部元信息 */}
        <footer className="relative z-10 text-center text-[11px] text-slate-400">
          Learn Agent Workbench · Multi-Model RAG &amp; HITL
        </footer>
      </section>
    </div>
  );
}
