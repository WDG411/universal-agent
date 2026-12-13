// 组合应用提供器与路由，使授权页面和登录页共享全局错误处理。

import { AppProviders } from './providers';  // 引入 ./providers 提供的能力。
import { AppRouter } from './router';  // 引入 ./router 提供的能力。

export function App() {  // 声明 App 的调用入口及其输入约定。
  return (  // 返回当前状态下的组件内容。
    <AppProviders>{/* 渲染 AppProviders 组件或元素。 */}
      <AppRouter />{/* 渲染 AppRouter 组件或元素。 */}
    </AppProviders>  // 结束 AppProviders 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
