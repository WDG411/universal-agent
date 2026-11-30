import { create } from 'zustand';
import type { UserInfo } from '@/protocol/api';
import { clearAccessToken, getAccessToken, setAccessToken } from '@/shared/api/token';
import { fetchCurrentUser } from './api';

interface AuthState {
  token: string | null;
  user: UserInfo | null;
  initialized: boolean;
  setSession: (token: string, user: UserInfo) => void;
  logout: () => void;
  bootstrap: () => Promise<void>;
}

export const useAuthStore = create<AuthState>((set) => ({
  token: getAccessToken(),
  user: null,
  initialized: false,

  setSession: (token, user) => {
    setAccessToken(token);
    set({ token, user, initialized: true });
  },

  logout: () => {
    clearAccessToken();
    set({ token: null, user: null, initialized: true });
  },

  bootstrap: async () => {
    const token = getAccessToken();
    if (!token) {
      set({ token: null, user: null, initialized: true });
      return;
    }
    try {
      const user = await fetchCurrentUser();
      set({ token, user, initialized: true });
    } catch {
      clearAccessToken();
      set({ token: null, user: null, initialized: true });
    }
  },
}));
