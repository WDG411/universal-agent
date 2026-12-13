// 统一的传输层密文字段状态机 Hook：
// 封装 isTransportSecret 识别、异步 WebCrypto 解密、明文回显、脏值检测与显隐切换，
// 消除表单弹窗与设置页中重复的密文解密样板代码与 render-phase setState。

import { useCallback, useEffect, useReducer } from 'react';
import {
  decryptTransportSecret,
  isTransportSecret,
  type DecryptSecretResult,
} from '@/shared/lib/secretTransport';

export interface TransportSecretState {
  resolvedRaw: string | null;
  resolvedValue: string;
  decryptError: string | null;
  draft: string | null;
  draftRaw: string | null;
  revealed: boolean;
}

export type TransportSecretAction =
  | { type: 'DECRYPT_RESULT'; raw: string; result: DecryptSecretResult }
  | { type: 'SET_DRAFT'; raw: string | null; value: string }
  | { type: 'TOGGLE_REVEAL' }
  | { type: 'RESET' };

export interface DerivedTransportSecretField {
  value: string;
  savedValue: string;
  isDirty: boolean;
  decrypting: boolean;
  decryptError: string | null;
  blocked: boolean;
  revealed: boolean;
}

export interface UseTransportSecretFieldOptions {
  /** 是否启用解密与回显（例如新建模式或弹窗关闭时可设为 false）。默认 true。 */
  enabled?: boolean;
}

export interface UseTransportSecretFieldResult extends DerivedTransportSecretField {
  setValue: (next: string) => void;
  toggleReveal: () => void;
  reset: () => void;
}

export function createTransportSecretState(): TransportSecretState {
  return {
    resolvedRaw: null,
    resolvedValue: '',
    decryptError: null,
    draft: null,
    draftRaw: null,
    revealed: false,
  };
}

export function transportSecretReducer(
  state: TransportSecretState,
  action: TransportSecretAction,
): TransportSecretState {
  switch (action.type) {
    case 'DECRYPT_RESULT':
      if (action.result.ok) {
        return {
          ...state,
          resolvedRaw: action.raw,
          resolvedValue: action.result.value ?? '',
          decryptError: null,
        };
      }
      return {
        ...state,
        resolvedRaw: action.raw,
        resolvedValue: '',
        decryptError: action.result.reason,
      };
    case 'SET_DRAFT':
      return {
        ...state,
        draft: action.value,
        draftRaw: action.raw,
      };
    case 'TOGGLE_REVEAL':
      return {
        ...state,
        revealed: !state.revealed,
      };
    case 'RESET':
      return {
        ...state,
        draft: null,
        draftRaw: null,
        revealed: false,
      };
  }
}

export function deriveTransportSecretFieldState(
  state: TransportSecretState,
  rawSecret: string | null | undefined,
  enabled = true,
): DerivedTransportSecretField {
  const normalizedRaw = enabled ? (rawSecret ?? null) : null;
  const needsDecrypt = Boolean(normalizedRaw && isTransportSecret(normalizedRaw));

  let savedValue = '';
  let decrypting = false;
  let decryptError: string | null = null;

  if (needsDecrypt) {
    if (state.resolvedRaw === normalizedRaw) {
      savedValue = state.resolvedValue;
      decryptError = state.decryptError;
    } else {
      decrypting = true;
    }
  } else if (normalizedRaw) {
    savedValue = normalizedRaw;
  }

  const blocked = decrypting || Boolean(decryptError);
  const activeDraft = state.draftRaw === normalizedRaw ? state.draft : null;
  const value = activeDraft ?? savedValue;
  const isDirty = !blocked && value !== savedValue;

  return {
    value,
    savedValue,
    isDirty,
    decrypting,
    decryptError,
    blocked,
    revealed: state.revealed,
  };
}

export function useTransportSecretField(
  rawSecret: string | null | undefined,
  options?: UseTransportSecretFieldOptions,
): UseTransportSecretFieldResult {
  const enabled = options?.enabled ?? true;
  const normalizedRaw = enabled ? (rawSecret ?? null) : null;
  const needsDecrypt = Boolean(normalizedRaw && isTransportSecret(normalizedRaw));

  const [state, dispatch] = useReducer(
    transportSecretReducer,
    undefined,
    createTransportSecretState,
  );

  useEffect(() => {
    if (!needsDecrypt || !normalizedRaw) {
      return undefined;
    }
    let cancelled = false;
    void decryptTransportSecret(normalizedRaw).then((result) => {
      if (cancelled) return;
      dispatch({ type: 'DECRYPT_RESULT', raw: normalizedRaw, result });
    });
    return () => {
      cancelled = true;
    };
  }, [needsDecrypt, normalizedRaw]);

  const setValue = useCallback(
    (next: string) => {
      dispatch({ type: 'SET_DRAFT', raw: normalizedRaw, value: next });
    },
    [normalizedRaw],
  );

  const toggleReveal = useCallback(() => {
    dispatch({ type: 'TOGGLE_REVEAL' });
  }, []);

  const reset = useCallback(() => {
    dispatch({ type: 'RESET' });
  }, []);

  const derived = deriveTransportSecretFieldState(state, rawSecret, enabled);

  return {
    ...derived,
    setValue,
    toggleReveal,
    reset,
  };
}
