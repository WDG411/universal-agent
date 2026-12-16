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
      const gitSha = (process.env.APP_GIT_SHA || 'dev').trim() || 'dev';
      const deployedAt = (process.env.APP_DEPLOYED_AT || '').trim();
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
        // @ricky0123/vad-web 在 numThreads = 1 CPU WASM 模式下仅加载标准版 ort-wasm-simd-threaded.{mjs,wasm}，
        // 排除 21MB 的 WebGPU/JSEP 变体以显著减小 dist/voice 体积。
        src: 'node_modules/onnxruntime-web/dist/ort-wasm-simd-threaded.{mjs,wasm}',
        dest: 'voice',
        rename: { stripBase: true },
      },
    ] }),
  ],
  build: {
    // livekit-client is a lazily imported external WebRTC SDK (~613 kB single ESM bundle).
    chunkSizeWarningLimit: 650,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (!id.includes('node_modules')) return undefined;
          if (
            id.includes('/react/') ||
            id.includes('/react-dom/') ||
            id.includes('/react-router') ||
            id.includes('/scheduler/')
          ) {
            return 'react-vendor';
          }
          if (
            id.includes('/recharts/') ||
            id.includes('/victory-vendor/') ||
            id.includes('/d3-')
          ) {
            return 'charts-vendor';
          }
          if (
            id.includes('/react-markdown/') ||
            id.includes('/rehype-highlight/') ||
            id.includes('/remark-gfm/') ||
            id.includes('/highlight.js/') ||
            id.includes('/lowlight/') ||
            id.includes('/micromark') ||
            id.includes('/mdast') ||
            id.includes('/hast') ||
            id.includes('/unified/')
          ) {
            return 'markdown-highlight';
          }
          if (id.includes('/motion/') || id.includes('/framer-motion/')) {
            return 'motion';
          }
          if (id.includes('/@radix-ui/')) {
            return 'radix-ui';
          }
          return undefined;
        },
      },
    },
  },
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
        ws: true,
      },
      '/health': {
        target: 'http://127.0.0.1:8000',
        changeOrigin: true,
      },
    },
  },
});
