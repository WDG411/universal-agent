// 登录与注册表单共享的查重状态图标、密码输入框与全局错误提示条组件。

import { AlertCircle, CheckCircle2, Eye, EyeOff, Loader2 } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { useState } from 'react';
import { cn } from '@/shared/lib/cn';
import { inputToneClass, type AvailabilityStatus } from '../utils';

export function AvailabilityStatusIcon({
  status,
  hasError,
}: {
  status: AvailabilityStatus;
  hasError: boolean;
}) {
  if (status === 'checking') {
    return (
      <Loader2
        aria-hidden="true"
        className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 animate-spin text-on-surface-variant"
      />
    );
  }
  if (status === 'available' && !hasError) {
    return (
      <CheckCircle2
        aria-hidden="true"
        className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-success"
      />
    );
  }
  if (hasError) {
    return (
      <AlertCircle
        aria-hidden="true"
        className="pointer-events-none absolute top-1/2 right-3 size-4 -translate-y-1/2 text-error"
      />
    );
  }
  return null;
}

interface PasswordFieldProps {
  id: string;
  label: string;
  value: string;
  placeholder: string;
  autoComplete: 'current-password' | 'new-password';
  error?: string;
  toggleShowLabel: string;
  toggleHideLabel: string;
  onChange: (value: string) => void;
  onBlur?: () => void;
}

export function PasswordField({
  id,
  label,
  value,
  placeholder,
  autoComplete,
  error,
  toggleShowLabel,
  toggleHideLabel,
  onChange,
  onBlur,
}: PasswordFieldProps) {
  const [visible, setVisible] = useState(false);
  const errorId = `${id}-error`;

  return (
    <div className="flex flex-col gap-1">
      <label htmlFor={id} className="text-[12px] leading-[16px] font-medium text-on-surface">
        {label}
      </label>
      <div className="relative flex items-center">
        <input
          id={id}
          type={visible ? 'text' : 'password'}
          value={value}
          aria-invalid={Boolean(error)}
          aria-describedby={error ? errorId : undefined}
          onChange={(e) => onChange(e.target.value)}
          onBlur={onBlur}
          placeholder={placeholder}
          autoComplete={autoComplete}
          className={cn(
            'w-full rounded-[16px] border bg-surface-container-low py-3 pr-11 pl-4 text-[14px] leading-[20px] text-on-surface placeholder:text-on-surface-variant transition-colors focus:bg-surface-container-lowest focus:outline-none focus:ring-2 dark:bg-surface-container dark:focus:bg-surface-container-lowest',
            inputToneClass(Boolean(error)),
          )}
        />
        <button
          type="button"
          aria-label={visible ? toggleHideLabel : toggleShowLabel}
          onClick={() => setVisible((prev) => !prev)}
          className="absolute right-2 inline-flex size-8 cursor-pointer items-center justify-center rounded-full text-on-surface-variant transition-colors hover:bg-surface-container-high"
        >
          {visible ? <EyeOff className="size-4.5" /> : <Eye className="size-4.5" />}
        </button>
      </div>
      {error ? (
        <p id={errorId} role="alert" className="mt-1 text-xs text-error">
          {error}
        </p>
      ) : null}
    </div>
  );
}

export function FormErrorBanner({ message }: { message: string | null }) {
  return (
    <AnimatePresence initial={false}>
      {message ? (
        <motion.div
          key="auth-error"
          role="alert"
          initial={{ opacity: 0, y: -4 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: -4 }}
          transition={{ duration: 0.15 }}
          className="flex items-start gap-2 rounded-xl border border-error/25 bg-error-container px-3.5 py-2.5 text-xs leading-relaxed text-on-error-container"
        >
          <AlertCircle className="mt-0.5 size-4 shrink-0 text-on-error-container" />
          <span>{message}</span>
        </motion.div>
      ) : null}
    </AnimatePresence>
  );
}
