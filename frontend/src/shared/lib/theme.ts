// 全站主题状态管理（浅色暖羊皮纸 / 深色暖炭黑 / 跟随系统），支持持久化与跨标签页同步。

import { create } from 'zustand';

export type ThemeMode = 'light' | 'dark' | 'system';
export type ResolvedTheme = 'light' | 'dark';

const THEME_STORAGE_KEY = 'ua_theme';

function readStoredMode(): ThemeMode {
  if (typeof window === 'undefined') return 'system';
  try {
    const raw = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (raw === 'light' || raw === 'dark' || raw === 'system') return raw;
  } catch {
    // 隐私模式可能禁用 localStorage
  }
  return 'system';
}

function getSystemTheme(): ResolvedTheme {
  if (typeof window === 'undefined' || !window.matchMedia) return 'light';
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function resolveTheme(mode: ThemeMode): ResolvedTheme {
  return mode === 'system' ? getSystemTheme() : mode;
}

function applyThemeToDom(resolved: ResolvedTheme): void {
  if (typeof document === 'undefined') return;
  document.documentElement.classList.toggle('dark', resolved === 'dark');
}

interface ThemeState {
  mode: ThemeMode;
  resolved: ResolvedTheme;
  setMode: (mode: ThemeMode) => void;
  toggleTheme: () => void;
}

const initialMode = readStoredMode();
const initialResolved = resolveTheme(initialMode);

export const useThemeStore = create<ThemeState>((set, get) => ({
  mode: initialMode,
  resolved: initialResolved,
  setMode(mode) {
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, mode);
    } catch {
      // 忽略存储异常
    }
    const resolved = resolveTheme(mode);
    applyThemeToDom(resolved);
    set({ mode, resolved });
  },
  toggleTheme() {
    const next: ThemeMode = get().resolved === 'dark' ? 'light' : 'dark';
    get().setMode(next);
  },
}));

export function initThemeSync(): () => void {
  const current = useThemeStore.getState();
  applyThemeToDom(current.resolved);

  if (typeof window === 'undefined') return () => {};

  const media = window.matchMedia?.('(prefers-color-scheme: dark)');
  const onMediaChange = () => {
    const { mode } = useThemeStore.getState();
    if (mode === 'system') {
      const resolved = getSystemTheme();
      applyThemeToDom(resolved);
      useThemeStore.setState({ resolved });
    }
  };

  const onStorage = (event: StorageEvent) => {
    if (event.key !== THEME_STORAGE_KEY) return;
    const mode = readStoredMode();
    const resolved = resolveTheme(mode);
    applyThemeToDom(resolved);
    useThemeStore.setState({ mode, resolved });
  };

  media?.addEventListener?.('change', onMediaChange);
  window.addEventListener('storage', onStorage);

  return () => {
    media?.removeEventListener?.('change', onMediaChange);
    window.removeEventListener('storage', onStorage);
  };
}
