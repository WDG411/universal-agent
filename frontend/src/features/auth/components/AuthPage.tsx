// 登录与注册认证页壳组件（桌面分屏、移动端首屏直达表单），登录与注册表单已解耦至独立子组件。

import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { motion } from 'motion/react';
import { BrandLogo } from '@/shared/components/ui/BrandLogo';
import { cn } from '@/shared/lib/cn';
import { fetchRegistrationStatus } from '../api';
import { AuthShowcasePanel } from './AuthShowcasePanel';
import { LoginForm } from './LoginForm';
import { RegisterForm } from './RegisterForm';

type AuthMode = 'login' | 'register';

export function AuthPage() {
  const [mode, setMode] = useState<AuthMode>('login');
  const registrationQuery = useQuery({
    queryKey: ['auth', 'registration-status'],
    queryFn: fetchRegistrationStatus,
  });
  const registrationEnabled = registrationQuery.data?.registration_enabled ?? true;
  const effectiveMode: AuthMode = registrationEnabled ? mode : 'login';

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
          <AuthShowcasePanel />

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
                      onClick={() => setMode(item)}
                      className={cn(
                        'relative cursor-pointer rounded-full py-2 text-xs font-medium transition-colors duration-200 focus:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30',
                        active ? 'text-[#1D4ED8]' : 'text-[#475569] hover:text-[#0F172A]',
                      )}
                    >
                      {active ? (
                        <motion.span
                          layoutId="auth-mode-pill"
                          transition={{ type: 'spring', stiffness: 480, damping: 36 }}
                          className="absolute inset-0 rounded-full bg-white shadow-sm"
                        />
                      ) : null}
                      <span className="relative z-10">{item === 'login' ? '登录' : '创建账号'}</span>
                    </button>
                  );
                })}
              </div>
            ) : (
              <p className="mb-5 rounded-xl border border-[#E2E8F0] bg-[#F8FAFC] px-3.5 py-2.5 text-xs text-[#475569]">
                当前已关闭新用户注册，请使用已有账号登录
              </p>
            )}

            {effectiveMode === 'login' ? <LoginForm /> : <RegisterForm />}
          </div>
        </motion.div>
      </main>

      <footer className="px-4 py-3 text-center text-xs text-[#475569] sm:px-6 sm:py-4 sm:text-[13px]">
        Universal Agent · 安全、私密的个人智能体工作台
      </footer>
    </div>
  );
}
