// 注册表单用户名与邮箱实时查重 Hook，内置防抖与请求序号防乱序回写。

import { useCallback, useEffect, useRef, useState } from 'react';
import { checkAuthAvailability } from '../api';
import { EMAIL_RE, type AvailabilityStatus } from '../utils';

interface UseAvailabilityCheckOptions {
  username: string;
  onFieldError: (field: 'username' | 'email', message?: string) => void;
}

export function useAvailabilityCheck({ username, onFieldError }: UseAvailabilityCheckOptions) {
  const [usernameStatus, setUsernameStatus] = useState<AvailabilityStatus>('idle');
  const [emailStatus, setEmailStatus] = useState<AvailabilityStatus>('idle');
  const usernameSeq = useRef(0);
  const emailSeq = useRef(0);

  const verifyUsername = useCallback(
    async (rawUsername: string) => {
      const trimmed = rawUsername.trim();
      if (trimmed.length === 0) {
        setUsernameStatus('idle');
        return;
      }
      if (trimmed.length < 2) {
        setUsernameStatus('idle');
        onFieldError('username', '用户名长度不能少于 2 个字符');
        return;
      }

      const seq = ++usernameSeq.current;
      setUsernameStatus('checking');
      try {
        const res = await checkAuthAvailability({ username: trimmed });
        if (seq !== usernameSeq.current) return;
        if (res.username_available === false) {
          setUsernameStatus('taken');
          onFieldError('username', '该用户名已被占用，请更换其他用户名');
        } else if (res.username_available === true) {
          setUsernameStatus('available');
          onFieldError('username', undefined);
        } else {
          setUsernameStatus('idle');
        }
      } catch {
        if (seq !== usernameSeq.current) return;
        setUsernameStatus('idle');
      }
    },
    [onFieldError],
  );

  const verifyEmail = useCallback(
    async (rawEmail: string) => {
      const trimmed = rawEmail.trim().toLowerCase();
      if (trimmed.length === 0) {
        setEmailStatus('idle');
        return;
      }
      if (!EMAIL_RE.test(trimmed)) {
        setEmailStatus('idle');
        onFieldError('email', '请输入正确的邮箱地址');
        return;
      }

      const seq = ++emailSeq.current;
      setEmailStatus('checking');
      try {
        const res = await checkAuthAvailability({ email: trimmed });
        if (seq !== emailSeq.current) return;
        if (res.email_available === false) {
          setEmailStatus('taken');
          onFieldError('email', '该邮箱已被注册，请直接登录或更换邮箱');
        } else if (res.email_available === true) {
          setEmailStatus('available');
          onFieldError('email', undefined);
        } else {
          setEmailStatus('idle');
        }
      } catch {
        if (seq !== emailSeq.current) return;
        setEmailStatus('idle');
      }
    },
    [onFieldError],
  );

  // 输入停顿 450ms 后自动实时校验用户名可用性
  useEffect(() => {
    const trimmed = username.trim();
    if (trimmed.length < 2) {
      usernameSeq.current += 1;
      return;
    }
    const timer = window.setTimeout(() => {
      void verifyUsername(trimmed);
    }, 450);
    return () => window.clearTimeout(timer);
  }, [username, verifyUsername]);

  return {
    usernameStatus,
    emailStatus,
    setUsernameStatus,
    setEmailStatus,
    verifyUsername,
    verifyEmail,
  };
}
