// 前端开发与构建配置。开发时在回环地址提供页面及同源 API 转发。

import path from 'node:path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  // React 插件处理 JSX 和热更新，Tailwind 插件根据项目源文件生成样式。
  plugins: [react(), tailwindcss()],
  resolve: {
    // @ 指向前端 src，和 TypeScript paths 使用同一路径。
    alias: {
      '@': path.resolve(import.meta.dirname, 'src'),
    },
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    // 端口占用前直接报告错误，避免旧地址与真实开发服务端口不一致。
    strictPort: true,
    proxy: {
      // 浏览器访问自己的源，代理把认证 RPC 和 SSE 转发给后端。
      '/api': {
        target: 'http://127.0.0.1:8000',
        changeOrigin: true,
      },
      // 用于验证前端代理和后端的完整连通路径。
      '/health': {
        target: 'http://127.0.0.1:8000',
        changeOrigin: true,
      },
    },
  },
});
