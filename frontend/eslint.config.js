// 前端 ESLint 入口。共用 JS 与 TS 规则，补充 React Hooks、Vite 热更新及分层单向依赖门禁。

import js from '@eslint/js'  // 引入 @eslint/js 提供的能力。
import globals from 'globals'  // 引入 globals 提供的能力。
import reactHooks from 'eslint-plugin-react-hooks'  // 引入 eslint-plugin-react-hooks 提供的能力。
import reactRefresh from 'eslint-plugin-react-refresh'  // 引入 eslint-plugin-react-refresh 提供的能力。
import tseslint from 'typescript-eslint'  // 引入 typescript-eslint 提供的能力。
import { defineConfig, globalIgnores } from 'eslint/config'  // 引入 eslint/config 提供的能力。

export default defineConfig([  // 补全当前数据结构或表达式的这一项。
  // 构建产物由工具生成，静态检查只覆盖源码。
  globalIgnores(['dist']),  // 执行 globalIgnores，更新或消费当前数据。
  {  // 结束或衔接当前声明、表达式或组件参数。
    // 应用规则限定 TypeScript 与 TSX 文件。
    files: ['**/*.{ts,tsx}'],  // 提供 files 的值或类型约束。
    extends: [  // 提供 extends 的值或类型约束。
      js.configs.recommended,  // 补全当前数据结构或表达式的这一项。
      tseslint.configs.recommended,  // 补全当前数据结构或表达式的这一项。
      reactHooks.configs.flat.recommended,  // 补全当前数据结构或表达式的这一项。
      reactRefresh.configs.vite,  // 补全当前数据结构或表达式的这一项。
    ],  // 结束或衔接当前声明、表达式或组件参数。
    languageOptions: {  // 提供 languageOptions 的值或类型约束。
      globals: globals.browser,  // 提供 globals 的值或类型约束。
    },  // 结束或衔接当前声明、表达式或组件参数。
  },  // 结束或衔接当前声明、表达式或组件参数。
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
])  // 结束或衔接当前声明、表达式或组件参数。
