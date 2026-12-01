// 统一浏览器端 API 前缀。相对地址由同源 Vite 代理或部署反向代理转发。

export const APP_CONFIG = {
  apiBase: '/api',
  inspectorDefaultOpen: false,
} as const;
