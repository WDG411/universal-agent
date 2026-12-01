// 登录与注册共享表单。提交失败时继续保留用户输入和可读错误。

import { useState, type FormEvent } from 'react';  // 使用 React 的状态和生命周期能力。
import { ArrowRight, Sparkles } from 'lucide-react';  // 使用轻量图标表达操作。
import { ApiError } from '@/shared/api/http';  // 引入 @/shared/api/http 提供的能力。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { Input } from '@/shared/components/ui/Input';  // 引入 @/shared/components/ui/Input 提供的能力。
import { loginAccount, registerAccount } from '../api';  // 引入 ../api 提供的能力。
import { useAuthStore } from '../store';  // 引入 ../store 提供的能力。

export function AuthPage() {  // 声明 AuthPage 的调用入口及其输入约定。
  const [mode, setMode] = useState<'login' | 'register'>('login');  // 从 Hook 取得并跟踪 mode。
  const [username, setUsername] = useState('');  // 从 Hook 取得并跟踪 username。
  const [password, setPassword] = useState('');  // 从 Hook 取得并跟踪 password。
  const [error, setError] = useState<string | null>(null);  // 从 Hook 取得并跟踪 error。
  const [submitting, setSubmitting] = useState(false);  // 从 Hook 取得并跟踪 submitting。

  const setSession = useAuthStore((state) => state.setSession);  // 从 Hook 取得并跟踪 setSession。

  // 阻止浏览器原生导航。注册成功后复用登录请求获取会话令牌。
  async function handleSubmit(event: FormEvent<HTMLFormElement>) {  // 声明 handleSubmit 的调用入口及其输入约定。
    event.preventDefault();  // 执行 event.preventDefault，更新或消费当前数据。
    setError(null);  // 执行 setError，更新或消费当前数据。
    setSubmitting(true);  // 执行 setSubmitting，更新或消费当前数据。

    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      if (mode === 'register') {  // 仅在当前条件满足时执行后续逻辑。
        await registerAccount({ username: username.trim(), password });  // 等待此异步操作完成再继续。
      }  // 结束或衔接当前声明、表达式或组件参数。
      const loginRes = await loginAccount({ username: username.trim(), password });  // 计算或保存 loginRes。
      // 将令牌和已核验用户写入会话，由认证路由切换页面。
      setSession(loginRes.access_token, loginRes.user);  // 执行 setSession，更新或消费当前数据。
    } catch (err) {  // 捕获请求或解析失败并提供界面反馈。
      if (err instanceof ApiError) {  // 仅在当前条件满足时执行后续逻辑。
        setError(err.message);  // 执行 setError，更新或消费当前数据。
      } else {  // 前面的条件未满足时处理替代路径。
        setError('网络请求失败，请确认后端服务已启动');  // 执行 setError，更新或消费当前数据。
      }  // 结束或衔接当前声明、表达式或组件参数。
    } finally {  // 成功和失败时都回收这次操作占用的状态。
      setSubmitting(false);  // 执行 setSubmitting，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <div /* 用容器组织本组内容和布局。 */
      className="relative flex min-h-full items-center justify-center bg-[#fbfbfb] px-4" /* 设置保持组件基础样式并合并局部样式。 */
      style={{  // 提供 style 的值或类型约束。
        backgroundImage: 'radial-gradient(#e4e4e7 1px, transparent 1px)',  // 提供 backgroundImage 的值或类型约束。
        backgroundSize: '24px 24px',  // 提供 backgroundSize 的值或类型约束。
      }} /* 结束或衔接当前声明、表达式或组件参数。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      <div className="animate-fade-up w-full max-w-[380px] rounded-2xl border border-zinc-200/90 bg-white p-7 shadow-[0_8px_30px_rgba(0,0,0,0.04)]">{/* 用容器组织本组内容和布局。 */}
        <div className="mb-7 flex flex-col items-center text-center">{/* 用容器组织本组内容和布局。 */}
          <div className="mb-3.5 flex h-11 w-11 items-center justify-center rounded-2xl bg-zinc-900 text-white shadow-sm">{/* 用容器组织本组内容和布局。 */}
            <Sparkles className="h-5 w-5" />{/* 渲染 Sparkles 组件或元素。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
          <h1 className="text-lg font-semibold tracking-tight text-zinc-950">Learn Agent</h1>{/* 渲染 h1 组件或元素。 */}
          <p className="mt-1 text-xs text-zinc-500">通用智能体协作与全链路验收工作台</p>{/* 呈现说明或提示文本。 */}
        </div>{/* 结束 div 对应的界面区域。 */}

        <div className="mb-5 grid grid-cols-2 rounded-xl bg-zinc-100 p-1 text-xs font-medium">{/* 用容器组织本组内容和布局。 */}
          <button /* 显示可操作按钮。 */
            type="button" /* 设置声明控件语义或载荷类型。 */
            onClick={() => {  // 设置在用户点击时触发动作。
              setMode('login');  // 执行 setMode，更新或消费当前数据。
              setError(null);  // 执行 setError，更新或消费当前数据。
            }} /* 结束或衔接当前声明、表达式或组件参数。 */
            className={`rounded-lg py-1.5 transition-all cursor-pointer ${  // 设置保持组件基础样式并合并局部样式。
              mode === 'login'  // 补全当前数据结构或表达式的这一项。
                ? 'bg-white text-zinc-950 shadow-2xs'  // 补全当前数据结构或表达式的这一项。
                : 'text-zinc-500 hover:text-zinc-800'  // 补全当前数据结构或表达式的这一项。
            }`} /* 补全当前数据结构或表达式的这一项。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            登录{/* 呈现当前控件的可见文本或子项。 */}
          </button>{/* 结束 button 对应的界面区域。 */}
          <button /* 显示可操作按钮。 */
            type="button" /* 设置声明控件语义或载荷类型。 */
            onClick={() => {  // 设置在用户点击时触发动作。
              setMode('register');  // 执行 setMode，更新或消费当前数据。
              setError(null);  // 执行 setError，更新或消费当前数据。
            }} /* 结束或衔接当前声明、表达式或组件参数。 */
            className={`rounded-lg py-1.5 transition-all cursor-pointer ${  // 设置保持组件基础样式并合并局部样式。
              mode === 'register'  // 补全当前数据结构或表达式的这一项。
                ? 'bg-white text-zinc-950 shadow-2xs'  // 补全当前数据结构或表达式的这一项。
                : 'text-zinc-500 hover:text-zinc-800'  // 补全当前数据结构或表达式的这一项。
            }`} /* 补全当前数据结构或表达式的这一项。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            注册{/* 呈现当前控件的可见文本或子项。 */}
          </button>{/* 结束 button 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}

        <form onSubmit={handleSubmit} className="space-y-4">{/* 建立用户输入和提交的表单。 */}
          <div>{/* 用容器组织本组内容和布局。 */}
            <label className="mb-1.5 block text-xs font-medium text-zinc-700">用户名</label>{/* 标注输入项并关联控件。 */}
            <Input /* 渲染 Input 组件或元素。 */
              value={username} /* 设置控件的当前值。 */
              onChange={(e) => setUsername(e.target.value)} /* 设置输入值变化时更新上层状态。 */
              placeholder="请输入用户名" /* 提供 placeholder 的值或类型约束。 */
              required /* 补全当前数据结构或表达式的这一项。 */
              minLength={2} /* 提供 minLength 的值或类型约束。 */
              autoComplete="username" /* 提供 autoComplete 的值或类型约束。 */
              className="h-10" /* 设置保持组件基础样式并合并局部样式。 */
            />{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </div>{/* 结束 div 对应的界面区域。 */}

          <div>{/* 用容器组织本组内容和布局。 */}
            <label className="mb-1.5 block text-xs font-medium text-zinc-700">密码</label>{/* 标注输入项并关联控件。 */}
            <Input /* 渲染 Input 组件或元素。 */
              type="password" /* 设置声明控件语义或载荷类型。 */
              value={password} /* 设置控件的当前值。 */
              onChange={(e) => setPassword(e.target.value)} /* 设置输入值变化时更新上层状态。 */
              placeholder={mode === 'register' ? '设置至少 6 位密码' : '请输入密码'} /* 提供 placeholder 的值或类型约束。 */
              required /* 补全当前数据结构或表达式的这一项。 */
              minLength={mode === 'register' ? 6 : 1} /* 提供 minLength 的值或类型约束。 */
              autoComplete={mode === 'register' ? 'new-password' : 'current-password'} /* 提供 autoComplete 的值或类型约束。 */
              className="h-10" /* 设置保持组件基础样式并合并局部样式。 */
            />{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </div>{/* 结束 div 对应的界面区域。 */}

          {error && (  // 补全当前数据结构或表达式的这一项。
            <div className="rounded-xl border border-red-200 bg-red-50/80 px-3.5 py-2.5 text-xs text-red-700">{/* 用容器组织本组内容和布局。 */}
              {error}{/* 将表达式计算的值放入当前界面区域。 */}
            </div>  // 结束 div 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

          <Button type="submit" className="h-10 w-full rounded-xl" disabled={submitting}>{/* 渲染 Button 组件或元素。 */}
            <span>{/* 渲染行内文字或图标。 */}
              {submitting ? '处理中...' : mode === 'login' ? '继续进入工作台' : '创建账号并进入'}{/* 将表达式计算的值放入当前界面区域。 */}
            </span>{/* 结束 span 对应的界面区域。 */}
            {!submitting && <ArrowRight className="h-3.5 w-3.5" />}{/* 仅在相应状态成立时显示这部分内容。 */}
          </Button>{/* 结束 Button 对应的界面区域。 */}
        </form>{/* 结束 form 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
