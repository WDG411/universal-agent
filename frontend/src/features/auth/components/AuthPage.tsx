// 登录与注册共享表单。提交失败时继续保留用户输入和可读错误。

import { useState, type FormEvent } from 'react';
import { ArrowRight, Sparkles } from 'lucide-react';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { loginAccount, registerAccount } from '../api';
import { useAuthStore } from '../store';

export function AuthPage() {
  const [mode, setMode] = useState<'login' | 'register'>('login');
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const setSession = useAuthStore((state) => state.setSession);

  // 阻止浏览器原生导航。注册成功后复用登录请求获取会话令牌。
  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setError(null);
    setSubmitting(true);

    try {
      if (mode === 'register') {
        await registerAccount({ username: username.trim(), password });
      }
      const loginRes = await loginAccount({ username: username.trim(), password });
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
    <div
      className="relative flex min-h-full items-center justify-center bg-[#fbfbfb] px-4"
      style={{
        backgroundImage: 'radial-gradient(#e4e4e7 1px, transparent 1px)',
        backgroundSize: '24px 24px',
      }}
    >
      <div className="animate-fade-up w-full max-w-[380px] rounded-2xl border border-zinc-200/90 bg-white p-7 shadow-[0_8px_30px_rgba(0,0,0,0.04)]">
        <div className="mb-7 flex flex-col items-center text-center">
          <div className="mb-3.5 flex h-11 w-11 items-center justify-center rounded-2xl bg-zinc-900 text-white shadow-sm">
            <Sparkles className="h-5 w-5" />
          </div>
          <h1 className="text-lg font-semibold tracking-tight text-zinc-950">Learn Agent</h1>
          <p className="mt-1 text-xs text-zinc-500">通用智能体协作与全链路验收工作台</p>
        </div>

        <div className="mb-5 grid grid-cols-2 rounded-xl bg-zinc-100 p-1 text-xs font-medium">
          <button
            type="button"
            onClick={() => {
              setMode('login');
              setError(null);
            }}
            className={`rounded-lg py-1.5 transition-all cursor-pointer ${
              mode === 'login'
                ? 'bg-white text-zinc-950 shadow-2xs'
                : 'text-zinc-500 hover:text-zinc-800'
            }`}
          >
            登录
          </button>
          <button
            type="button"
            onClick={() => {
              setMode('register');
              setError(null);
            }}
            className={`rounded-lg py-1.5 transition-all cursor-pointer ${
              mode === 'register'
                ? 'bg-white text-zinc-950 shadow-2xs'
                : 'text-zinc-500 hover:text-zinc-800'
            }`}
          >
            注册
          </button>
        </div>

        <form onSubmit={handleSubmit} className="space-y-4">
          <div>
            <label className="mb-1.5 block text-xs font-medium text-zinc-700">用户名</label>
            <Input
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="请输入用户名"
              required
              minLength={2}
              autoComplete="username"
              className="h-10"
            />
          </div>

          <div>
            <label className="mb-1.5 block text-xs font-medium text-zinc-700">密码</label>
            <Input
              type="password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              placeholder={mode === 'register' ? '设置至少 6 位密码' : '请输入密码'}
              required
              minLength={mode === 'register' ? 6 : 1}
              autoComplete={mode === 'register' ? 'new-password' : 'current-password'}
              className="h-10"
            />
          </div>

          {error && (
            <div className="rounded-xl border border-red-200 bg-red-50/80 px-3.5 py-2.5 text-xs text-red-700">
              {error}
            </div>
          )}

          <Button type="submit" className="h-10 w-full rounded-xl" disabled={submitting}>
            <span>
              {submitting ? '处理中...' : mode === 'login' ? '继续进入工作台' : '创建账号并进入'}
            </span>
            {!submitting && <ArrowRight className="h-3.5 w-3.5" />}
          </Button>
        </form>
      </div>
    </div>
  );
}
