import { create } from 'zustand';
import type { AuthUser } from '@/protocol/auth';
import { configureAuthTokenProvider, configureUnauthorizedHandler } from '@/shared/api/http';

const STORAGE_KEY = 'agent_react_v2_auth';

interface PersistedAuth {
  accessToken: string;
  user: AuthUser;
}

function readPersistedAuth(): PersistedAuth | null {
  if (typeof globalThis.localStorage === 'undefined') {
    return null;
  }
  try {
    const raw = globalThis.localStorage.getItem(STORAGE_KEY);
    if (!raw) {
      return null;
    }
    const parsed = JSON.parse(raw) as Partial<PersistedAuth>;
    if (typeof parsed.accessToken === 'string' && parsed.accessToken && parsed.user) {
      return { accessToken: parsed.accessToken, user: parsed.user };
    }
  } catch {
    // 忽略损坏的本地缓存
  }
  return null;
}

function writePersistedAuth(session: PersistedAuth | null): void {
  if (typeof globalThis.localStorage === 'undefined') {
    return;
  }
  try {
    if (!session) {
      globalThis.localStorage.removeItem(STORAGE_KEY);
    } else {
      globalThis.localStorage.setItem(STORAGE_KEY, JSON.stringify(session));
    }
  } catch {
    // 忽略存储配额错误
  }
}

export interface AuthState {
  accessToken: string | null;
  user: AuthUser | null;
  setSession: (accessToken: string, user: AuthUser) => void;
  updateUser: (user: AuthUser) => void;
  clearSession: () => void;
}

const initial = readPersistedAuth();

export const useAuthStore = create<AuthState>((set) => ({
  accessToken: initial?.accessToken ?? null,
  user: initial?.user ?? null,
  setSession: (accessToken, user) => {
    writePersistedAuth({ accessToken, user });
    set({ accessToken, user });
  },
  updateUser: (user) => {
    set((state) => {
      if (state.accessToken) {
        writePersistedAuth({ accessToken: state.accessToken, user });
      }
      return { user };
    });
  },
  clearSession: () => {
    writePersistedAuth(null);
    set({ accessToken: null, user: null });
  },
}));

configureAuthTokenProvider(() => useAuthStore.getState().accessToken);
configureUnauthorizedHandler(() => useAuthStore.getState().clearSession());
