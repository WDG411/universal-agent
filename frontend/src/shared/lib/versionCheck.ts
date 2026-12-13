// 全局前端版本更新探测：切回前台、窗口聚焦或懒加载分片失效时按事件静默检测线上构建 SHA，零后台定时轮询。

import { toast } from 'sonner';

export interface FrontendVersionPayload {
  git_sha: string | null;
  deployed_at: string | null;
}

const UPDATE_TOAST_ID = 'app-update-available';
const FOCUS_THROTTLE_MS = 60_000;
const IGNORED_SHAS = new Set(['dev', 'local', 'unknown']);

function readMetaContent(doc: Document, name: string): string | null {
  const content = doc.querySelector(`meta[name="${name}"]`)?.getAttribute('content')?.trim();
  return content || null;
}

export function getLoadedFrontendVersion(): FrontendVersionPayload {
  if (typeof document === 'undefined') {
    return { git_sha: null, deployed_at: null };
  }
  return {
    git_sha: readMetaContent(document, 'app-git-sha'),
    deployed_at: readMetaContent(document, 'app-deployed-at'),
  };
}

export async function fetchLatestFrontendVersion(): Promise<FrontendVersionPayload> {
  const response = await fetch('/', { cache: 'no-store' });
  if (!response.ok) {
    throw new Error(`前端版本检查失败（HTTP ${response.status}）`);
  }
  const html = await response.text();
  const parsed = new DOMParser().parseFromString(html, 'text/html');
  return {
    git_sha: readMetaContent(parsed, 'app-git-sha'),
    deployed_at: readMetaContent(parsed, 'app-deployed-at'),
  };
}

export function isTrackableSha(sha: string | null | undefined): sha is string {
  return Boolean(sha && !IGNORED_SHAS.has(sha.toLowerCase()));
}

export function notifyFrontendUpdateAvailable(nextSha: string): void {
  const shortNext = nextSha.length > 10 ? nextSha.slice(0, 7) : nextSha;
  toast.info(`发现新版本 ${shortNext}`, {
    id: UPDATE_TOAST_ID,
    duration: Infinity,
    action: {
      label: '刷新',
      onClick: () => window.location.reload(),
    },
  });
}

export function initFrontendUpdateWatcher(): () => void {
  if (typeof window === 'undefined' || typeof document === 'undefined') {
    return () => {};
  }

  const loadedSha = getLoadedFrontendVersion().git_sha;
  if (!isTrackableSha(loadedSha)) {
    return () => {};
  }

  let inFlight = false;
  let lastCheckedAt = 0;
  let notifiedSha: string | null = null;

  const checkForUpdate = async (force = false) => {
    if (inFlight || (!force && document.visibilityState === 'hidden')) return;
    const now = Date.now();
    if (!force && now - lastCheckedAt < FOCUS_THROTTLE_MS) return;

    inFlight = true;
    lastCheckedAt = now;
    try {
      const remote = await fetchLatestFrontendVersion();
      if (
        isTrackableSha(remote.git_sha)
        && remote.git_sha !== loadedSha
        && remote.git_sha !== notifiedSha
      ) {
        notifiedSha = remote.git_sha;
        notifyFrontendUpdateAvailable(remote.git_sha);
      }
    } catch {
      // 网络波动时静默忽略，等待下次切回前台或资源加载事件再试。
    } finally {
      inFlight = false;
    }
  };

  const handleVisibilityChange = () => {
    if (document.visibilityState === 'visible') {
      void checkForUpdate(false);
    }
  };

  const handleFocus = () => {
    void checkForUpdate(false);
  };

  const handlePreloadError = () => {
    void checkForUpdate(true);
  };

  document.addEventListener('visibilitychange', handleVisibilityChange);
  window.addEventListener('focus', handleFocus);
  window.addEventListener('vite:preloadError', handlePreloadError);

  return () => {
    document.removeEventListener('visibilitychange', handleVisibilityChange);
    window.removeEventListener('focus', handleFocus);
    window.removeEventListener('vite:preloadError', handlePreloadError);
  };
}
