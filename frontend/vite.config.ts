// 前端开发与构建配置。开发时在回环地址提供页面及同源 API 转发。

import path from 'node:path';  // 引入 node:path 提供的能力。
import tailwindcss from '@tailwindcss/vite';  // 将 Tailwind 样式生成接入 Vite。
import react from '@vitejs/plugin-react';  // 引入 @vitejs/plugin-react 提供的能力。
import { defineConfig } from 'vite';  // 引入 vite 提供的能力。
import { viteStaticCopy } from 'vite-plugin-static-copy';

export default defineConfig({  // 补全当前数据结构或表达式的这一项。
  // React 插件处理 JSX 和热更新，Tailwind 插件根据项目源文件生成样式。
  plugins: [
    react(),
    tailwindcss(),
    viteStaticCopy({ targets: [
      {
        src: 'node_modules/@ricky0123/vad-web/dist/{silero_vad_v5.onnx,vad.worklet.bundle.min.js}',
        dest: 'voice',
        rename: { stripBase: true },
      },
      {
        src: 'node_modules/onnxruntime-web/dist/ort-wasm-simd-threaded.{mjs,wasm}',
        dest: 'voice',
        rename: { stripBase: true },
      },
    ] }),
  ],
  resolve: {  // 提供 resolve 的值或类型约束。
    // @ 指向前端 src，和 TypeScript paths 使用同一路径。
    alias: {  // 提供 alias 的值或类型约束。
      '@': path.resolve(import.meta.dirname, 'src'),  // 补全当前数据结构或表达式的这一项。
    },  // 结束或衔接当前声明、表达式或组件参数。
  },  // 结束或衔接当前声明、表达式或组件参数。
  server: {  // 提供 server 的值或类型约束。
    host: '127.0.0.1',  // 记录限定开发服务的监听地址。
    port: 5173,  // 记录固定开发服务监听端口。
    // 端口占用前直接报告错误，避免旧地址与真实开发服务端口不一致。
    strictPort: true,  // 提供 strictPort 的值或类型约束。
    proxy: {  // 提供 proxy 的值或类型约束。
      // 浏览器访问自己的源，代理把认证 RPC 和 SSE 转发给后端。
      '/api': {  // 使用这段固定文本、标签或类名。
        target: 'http://127.0.0.1:8000',  // 记录配置代理实际连接的后端地址。
        changeOrigin: true,  // 记录将代理请求的 Host 改为目标服务。
      },  // 结束或衔接当前声明、表达式或组件参数。
      // 用于验证前端代理和后端的完整连通路径。
      '/health': {  // 使用这段固定文本、标签或类名。
        target: 'http://127.0.0.1:8000',  // 记录配置代理实际连接的后端地址。
        changeOrigin: true,  // 记录将代理请求的 Host 改为目标服务。
      },  // 结束或衔接当前声明、表达式或组件参数。
    },  // 结束或衔接当前声明、表达式或组件参数。
  },  // 结束或衔接当前声明、表达式或组件参数。
});  // 结束或衔接当前声明、表达式或组件参数。
