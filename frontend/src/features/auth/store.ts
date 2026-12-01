// 保存令牌、公开用户资料和启动状态。刷新用现有令牌重新向服务器验证用户。

import { create } from 'zustand';  // 创建可订阅的界面状态。
import type { UserInfo } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { clearAccessToken, getAccessToken, setAccessToken } from '@/shared/api/token';  // 引入 @/shared/api/token 提供的能力。
import { fetchCurrentUser } from './api';  // 引入 ./api 提供的能力。

interface AuthState {  // 定义 AuthState 所使用的字段或可选类型。
  token: string | null;  // 记录登录后的访问令牌。
  user: UserInfo | null;  // 提供 user 的值或类型约束。
  initialized: boolean;  // 提供 initialized 的值或类型约束。
  setSession: (token: string, user: UserInfo) => void;  // 提供 setSession 的值或类型约束。
  logout: () => void;  // 提供 logout 的值或类型约束。
  bootstrap: () => Promise<void>;  // 提供 bootstrap 的值或类型约束。
}  // 结束或衔接当前声明、表达式或组件参数。

export const useAuthStore = create<AuthState>((set) => ({  // 补全当前数据结构或表达式的这一项。
  token: getAccessToken(),  // 记录登录后的访问令牌。
  user: null,  // 提供 user 的值或类型约束。
  initialized: false,  // 提供 initialized 的值或类型约束。

  setSession: (token, user) => {  // 提供 setSession 的值或类型约束。
    setAccessToken(token);  // 执行 setAccessToken，更新或消费当前数据。
    set({ token, user, initialized: true });  // 执行 set，更新或消费当前数据。
  },  // 结束或衔接当前声明、表达式或组件参数。

  logout: () => {  // 提供 logout 的值或类型约束。
    clearAccessToken();  // 执行 clearAccessToken，更新或消费当前数据。
    set({ token: null, user: null, initialized: true });  // 执行 set，更新或消费当前数据。
  },  // 结束或衔接当前声明、表达式或组件参数。

  // 恢复时读取令牌并查当前用户。查询失败则清除身份，退出初始化。
  bootstrap: async () => {  // 提供 bootstrap 的值或类型约束。
    const token = getAccessToken();  // 计算或保存登录后的访问令牌。
    if (!token) {  // 仅在当前条件满足时执行后续逻辑。
      set({ token: null, user: null, initialized: true });  // 执行 set，更新或消费当前数据。
      return;  // 补全当前数据结构或表达式的这一项。
    }  // 结束或衔接当前声明、表达式或组件参数。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      const user = await fetchCurrentUser();  // 计算或保存 user。
      set({ token: getAccessToken(), user, initialized: true });  // 执行 set，更新或消费当前数据。
    } catch {  // 补全当前数据结构或表达式的这一项。
      clearAccessToken();  // 执行 clearAccessToken，更新或消费当前数据。
      set({ token: null, user: null, initialized: true });  // 执行 set，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  },  // 结束或衔接当前声明、表达式或组件参数。
}));  // 结束或衔接当前声明、表达式或组件参数。
