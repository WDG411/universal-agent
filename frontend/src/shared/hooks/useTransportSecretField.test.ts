import { describe, expect, it } from 'vitest';
import {
  createTransportSecretState,
  deriveTransportSecretFieldState,
  transportSecretReducer,
} from './useTransportSecretField';

describe('useTransportSecretField state machine', () => {
  it('handles plaintext secrets immediately without blocking', () => {
    const state = createTransportSecretState();
    const derived = deriveTransportSecretFieldState(state, 'plain-secret-123');

    expect(derived).toEqual({
      value: 'plain-secret-123',
      savedValue: 'plain-secret-123',
      isDirty: false,
      decrypting: false,
      decryptError: null,
      blocked: false,
      revealed: false,
    });
  });

  it('starts in decrypting & blocked state for encrypted transport secrets and resolves on success', () => {
    const raw = 'enc:v1:key.iv.cipher';
    const initial = createTransportSecretState();

    const pending = deriveTransportSecretFieldState(initial, raw);
    expect(pending.decrypting).toBe(true);
    expect(pending.blocked).toBe(true);
    expect(pending.value).toBe('');
    expect(pending.isDirty).toBe(false);

    const resolvedState = transportSecretReducer(initial, {
      type: 'DECRYPT_RESULT',
      raw,
      result: { ok: true, value: 'decrypted-token' },
    });
    const resolved = deriveTransportSecretFieldState(resolvedState, raw);
    expect(resolved).toEqual({
      value: 'decrypted-token',
      savedValue: 'decrypted-token',
      isDirty: false,
      decrypting: false,
      decryptError: null,
      blocked: false,
      revealed: false,
    });
  });

  it('stays blocked and surfaces decryptError on decryption failure', () => {
    const raw = 'enc:v1:bad.iv.cipher';
    const failedState = transportSecretReducer(createTransportSecretState(), {
      type: 'DECRYPT_RESULT',
      raw,
      result: { ok: false, reason: '凭据解密失败' },
    });
    const derived = deriveTransportSecretFieldState(failedState, raw);

    expect(derived.decrypting).toBe(false);
    expect(derived.decryptError).toBe('凭据解密失败');
    expect(derived.blocked).toBe(true);
    expect(derived.value).toBe('');
    expect(derived.isDirty).toBe(false);
  });

  it('tracks draft edits, dirty flag, reveal toggle, and reset', () => {
    const raw = 'enc:v1:k.i.c';
    let state = transportSecretReducer(createTransportSecretState(), {
      type: 'DECRYPT_RESULT',
      raw,
      result: { ok: true, value: 'initial-pass' },
    });

    state = transportSecretReducer(state, { type: 'SET_DRAFT', raw, value: 'updated-pass' });
    state = transportSecretReducer(state, { type: 'TOGGLE_REVEAL' });

    const edited = deriveTransportSecretFieldState(state, raw);
    expect(edited.value).toBe('updated-pass');
    expect(edited.savedValue).toBe('initial-pass');
    expect(edited.isDirty).toBe(true);
    expect(edited.revealed).toBe(true);

    state = transportSecretReducer(state, { type: 'RESET' });
    const afterReset = deriveTransportSecretFieldState(state, raw);
    expect(afterReset.value).toBe('initial-pass');
    expect(afterReset.isDirty).toBe(false);
    expect(afterReset.revealed).toBe(false);
  });

  it('drops stale draft and re-enters decrypting when rawSecret rotates to a new ciphertext', () => {
    const raw1 = 'enc:v1:one.iv.cipher';
    const raw2 = 'enc:v1:two.iv.cipher';
    let state = transportSecretReducer(createTransportSecretState(), {
      type: 'DECRYPT_RESULT',
      raw: raw1,
      result: { ok: true, value: 'secret-1' },
    });
    state = transportSecretReducer(state, { type: 'SET_DRAFT', raw: raw1, value: 'unsaved-edit' });

    const rotated = deriveTransportSecretFieldState(state, raw2);
    expect(rotated.decrypting).toBe(true);
    expect(rotated.blocked).toBe(true);
    expect(rotated.value).toBe('');
    expect(rotated.isDirty).toBe(false);
  });

  it('disables decryption and returns empty savedValue when enabled is false', () => {
    const raw = 'enc:v1:key.iv.cipher';
    let state = createTransportSecretState();
    const disabled = deriveTransportSecretFieldState(state, raw, false);
    expect(disabled.decrypting).toBe(false);
    expect(disabled.blocked).toBe(false);
    expect(disabled.savedValue).toBe('');
    expect(disabled.value).toBe('');

    state = transportSecretReducer(state, { type: 'SET_DRAFT', raw: null, value: 'new-pass' });
    const creating = deriveTransportSecretFieldState(state, raw, false);
    expect(creating.value).toBe('new-pass');
    expect(creating.isDirty).toBe(true);
  });
});
