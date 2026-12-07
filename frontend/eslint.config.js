// 前端 ESLint 入口。共用 JS 与 TS 规则，补充 React Hooks、Vite 热更新及分层单向依赖门禁。

import js from '@eslint/js'
import globals from 'globals'
import reactHooks from 'eslint-plugin-react-hooks'
import reactRefresh from 'eslint-plugin-react-refresh'
import tseslint from 'typescript-eslint'
import { defineConfig, globalIgnores } from 'eslint/config'

export default defineConfig([
  // 构建产物由工具生成，静态检查只覆盖源码。
  globalIgnores(['dist']),
  {
    // 应用规则限定 TypeScript 与 TSX 文件。
    files: ['**/*.{ts,tsx}'],
    extends: [
      js.configs.recommended,
      tseslint.configs.recommended,
      reactHooks.configs.flat.recommended,
      reactRefresh.configs.vite,
    ],
    languageOptions: {
      globals: globals.browser,
    },
  },
  {
    // 分层门禁：shared 禁止反向依赖 features 或 app。
    files: ['src/shared/**/*.{ts,tsx}'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              group: ['@/features/*', '@/app/*'],
              message: '分层架构红线：shared 层禁止反向依赖 features 或 app',
            },
          ],
        },
      ],
    },
  },
  {
    // 分层门禁：protocol 仅承载纯契约类型，禁止反向依赖上层模块。
    files: ['src/protocol/**/*.{ts,tsx}'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              group: ['@/features/*', '@/app/*', '@/shared/*'],
              message: '分层架构红线：protocol 层禁止反向依赖 features、app 或 shared',
            },
          ],
        },
      ],
    },
  },
  {
    // 分层门禁：禁止跨 feature 直接读写业务运行时内部 Zustand store（如 conversations/runtime/store）。
    files: ['src/features/**/*.{ts,tsx}'],
    ignores: ['src/features/conversations/**'],
    rules: {
      'no-restricted-imports': [
        'error',
        {
          patterns: [
            {
              group: ['@/features/conversations/runtime/store', '@/features/*/runtime/store'],
              message: '分层架构红线：禁止跨 feature 直接导入内部运行时 Zustand store',
            },
          ],
        },
      ],
    },
  },
])
