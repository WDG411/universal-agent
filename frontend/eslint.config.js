// 前端 ESLint 入口。共用 JS 与 TS 规则，补充 React Hooks 和 Vite 热更新约束。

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
])
