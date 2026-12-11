import { afterEach, describe, expect, it, vi } from 'vitest';
import { createClipboardCopyController } from './useClipboardCopy';

describe('createClipboardCopyController', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('copies text and resets copied state after resetMs', async () => {
    vi.useFakeTimers();
    const states: boolean[] = [];
    const writeText = vi.fn().mockResolvedValue(undefined);
    const controller = createClipboardCopyController({
      resetMs: 1500,
      writeText,
      onCopiedChange: (value) => states.push(value),
    });

    await expect(controller.copy('hello')).resolves.toBe(true);
    expect(writeText).toHaveBeenCalledWith('hello');
    expect(states).toEqual([true]);

    vi.advanceTimersByTime(1499);
    expect(states).toEqual([true]);

    vi.advanceTimersByTime(1);
    expect(states).toEqual([true, false]);
  });

  it('clears pending timeout on dispose so unmounted components never receive state updates', async () => {
    vi.useFakeTimers();
    const onCopiedChange = vi.fn();
    const controller = createClipboardCopyController({
      resetMs: 1600,
      writeText: async () => undefined,
      onCopiedChange,
    });

    await controller.copy('secret');
    expect(onCopiedChange).toHaveBeenCalledTimes(1);

    controller.dispose();
    vi.advanceTimersByTime(5000);
    expect(onCopiedChange).toHaveBeenCalledTimes(1);
  });

  it('returns false without throwing on empty text or clipboard rejection', async () => {
    const onCopiedChange = vi.fn();
    const controller = createClipboardCopyController({
      writeText: async () => {
        throw new Error('denied');
      },
      onCopiedChange,
    });

    await expect(controller.copy('')).resolves.toBe(false);
    await expect(controller.copy('token')).resolves.toBe(false);
    expect(onCopiedChange).not.toHaveBeenCalled();
  });
});
