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
    <div>
      <label htmlFor={id} className="mb-1.5 block text-xs font-medium text-on-surface">
        {label}
      </label>
      <div className="relative">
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
            'h-11 w-full rounded-xl border bg-surface-container-low/70 px-3.5 pr-10 text-sm text-on-surface placeholder:text-on-surface-variant/65 transition-colors focus:bg-surface-container-lowest focus:outline-none focus:ring-2 dark:bg-surface-container dark:focus:bg-surface-container-high',
            inputToneClass(Boolean(error)),
          )}
        />
        <button
          type="button"
          aria-label={visible ? toggleHideLabel : toggleShowLabel}
          onClick={() => setVisible((prev) => !prev)}
          className="absolute top-1/2 right-2.5 -translate-y-1/2 cursor-pointer text-on-surface-variant transition-colors hover:text-primary"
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
