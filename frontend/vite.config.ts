// 前端开发与构建配置。开发时在回环地址提供页面及同源 API 转发，构建时向 index.html 注入部署版本元信息。

import path from 'node:path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, type HtmlTagDescriptor, type Plugin } from 'vite';
import { viteStaticCopy } from 'vite-plugin-static-copy';

function injectDeployVersionPlugin(): Plugin {
  return {
    name: 'inject-deploy-version',
    transformIndexHtml() {
      const gitSha = (process.env.APP_GIT_SHA || process.env.VITE_APP_GIT_SHA || 'dev').trim() || 'dev';
      const deployedAt = (process.env.APP_DEPLOYED_AT || process.env.VITE_APP_DEPLOYED_AT || '').trim();
      const tags: HtmlTagDescriptor[] = [
        {
          tag: 'meta',
          attrs: { name: 'app-git-sha', content: gitSha },
          injectTo: 'head',
        },
      ];
      if (deployedAt) {
        tags.push({
          tag: 'meta',
          attrs: { name: 'app-deployed-at', content: deployedAt },
          injectTo: 'head',
        });
      }
      return tags;
    },
  };
}

export default defineConfig({
  plugins: [
    react(),
    tailwindcss(),
    injectDeployVersionPlugin(),
    viteStaticCopy({ targets: [
      {
        src: 'node_modules/@ricky0123/vad-web/dist/{silero_vad_v5.onnx,vad.worklet.bundle.min.js}',
        dest: 'voice',
        rename: { stripBase: true },
      },
      {
        src: 'node_modules/onnxruntime-web/dist/ort-wasm-simd-threaded*.{mjs,wasm}',
        dest: 'voice',
        rename: { stripBase: true },
      },
    ] }),
  ],
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, 'src'),
    },
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:8000',
        changeOrigin: true,
      },
      '/health': {
        target: 'http://127.0.0.1:8000',
        changeOrigin: true,
      },
    },
  },
});
