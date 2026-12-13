// 注册邮箱验证码发送与倒计时 Hook。

import { useEffect, useState } from 'react';
import { ApiError } from '@/shared/api/http';
import { sendRegisterEmailCode } from '../api';
import { EMAIL_RE, type AvailabilityStatus } from '../utils';

interface SendCodeCallbacks {
  onFieldError: (field: 'email' | 'emailCode', message?: string) => void;
  onEmailTaken: () => void;
  onFormError: (message: string | null) => void;
}

export function useEmailCodeCooldown() {
  const [sendingCode, setSendingCode] = useState(false);
  const [cooldown, setCooldown] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (cooldown <= 0) return;
    const timer = window.setInterval(() => {
      setCooldown((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [cooldown]);

  async function sendCode(email: string, emailStatus: AvailabilityStatus, callbacks: SendCodeCallbacks) {
    callbacks.onFormError(null);
    setNotice(null);
    const trimmedEmail = email.trim().toLowerCase();
    if (!EMAIL_RE.test(trimmedEmail)) {
      callbacks.onFieldError('email', '请先输入正确的邮箱地址');
      return;
    }
    if (emailStatus === 'taken') {
      callbacks.onFieldError('email', '该邮箱已被注册，请直接登录或更换邮箱');
      return;
    }

    setSendingCode(true);
    try {
      const res = await sendRegisterEmailCode({ email: trimmedEmail });
      callbacks.onFieldError('email', undefined);
      callbacks.onFieldError('emailCode', undefined);
      setCooldown(res.cooldown_seconds || 60);
      setNotice(`验证码已发送至 ${trimmedEmail}，5 分钟内有效`);
    } catch (err) {
      if (err instanceof ApiError) {
        if (err.code === 'EMAIL_ALREADY_EXISTS') {
          callbacks.onEmailTaken();
          callbacks.onFieldError('email', err.message);
        } else if (err.code?.startsWith('EMAIL_CODE')) {
          callbacks.onFieldError('emailCode', err.message);
        } else {
          callbacks.onFormError(err.message);
        }
      } else {
        callbacks.onFormError('发送验证码失败，请稍后重试');
      }
    } finally {
      setSendingCode(false);
    }
  }

  return { sendingCode, cooldown, notice, setNotice, sendCode };
}
