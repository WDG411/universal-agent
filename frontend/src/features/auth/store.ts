import { ApiError } from '@/shared/api/http';
import { SessionChangedError } from '@/shared/api/token';
// 保存令牌、公开用户资料和启动状态。启动和跨标签页切换时均按令牌快照防竞态加载。

import { create } from 'zustand';
import type { UserInfo } from '@/protocol/api';
import {
  bindPageSession,
  clearAccessToken,
  getAccessToken,
  setAccessToken,
} from '@/shared/api/token';
import { fetchCurrentUser } from './api';

interface AuthState {
  token: string | null;
  user: UserInfo | null;
  initialized: boolean;
  bootstrapError: string | null;
  setSession: (token: string, user: UserInfo) => void;
  updateUser: (patch: Partial<UserInfo>) => void;
  logout: () => void;
  clearLocalSession: () => void;
  bootstrap: () => Promise<void>;
}

let bootstrapSeq = 0;

export const useAuthStore = create<AuthState>((set) => ({
  token: getAccessToken(),
  user: null,
  initialized: false,
  bootstrapError: null,

  setSession: (token, user) => {
    bootstrapSeq += 1;
    setAccessToken(token);
    bindPageSession(token);
    set({ token, user, initialized: true, bootstrapError: null });
  },

  updateUser: (patch) => {
    set((state) => (state.user ? { user: { ...state.user, ...patch } } : state));
  },

  logout: () => {
    bootstrapSeq += 1;
    clearAccessToken();
    set({ token: null, user: null, initialized: true, bootstrapError: null });
  },

  // 仅清理当前标签页内存状态，不改写已被其他标签页更新的共享存储。
  clearLocalSession: () => {
    bootstrapSeq += 1;
    bindPageSession(null);
    set({ token: null, user: null, initialized: true, bootstrapError: null });
  },

  bootstrap: async () => {
    const seq = ++bootstrapSeq;
    const snapshot = getAccessToken();
    bindPageSession(snapshot);
    if (!snapshot) {
      set({ token: null, user: null, initialized: true, bootstrapError: null });
      return;
    }
    set({ initialized: false, bootstrapError: null });
    try {
      const user = await fetchCurrentUser();
      if (seq !== bootstrapSeq) return;
      const latest = getAccessToken();
      if (!latest) {
        bindPageSession(null);
        set({ token: null, user: null, initialized: true, bootstrapError: null });
        return;
      }
      bindPageSession(latest);
      set({ token: latest, user, initialized: true, bootstrapError: null });
    } catch (error) {
      if (seq !== bootstrapSeq) return;
      const isAuthRejected =
        error instanceof SessionChangedError ||
        (error instanceof ApiError && (error.status === 401 || error.status === 403));
      if (isAuthRejected) {
        // 仅当共享存储仍为本次失败的令牌时才清理，避免误清另一标签页刚登录的新账号。
        if (getAccessToken() === snapshot) {
          clearAccessToken();
        } else {
          bindPageSession(null);
        }
        set({ token: null, user: null, initialized: true, bootstrapError: null });
      } else {
        // 网络抖动或网关 5xx 时保留令牌，避免把有效登录用户误踢出。
        const message =
          error instanceof Error && error.message
            ? error.message
            : '无法连接服务器，请检查网络后重试';
        set({ token: getAccessToken(), user: null, initialized: true, bootstrapError: message });
      }
    }
  },
}));
