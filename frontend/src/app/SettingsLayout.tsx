// 设置独立于会话侧栏。左侧集中放设置菜单，右侧渲染当前设置页面。

import { ArrowLeft, Boxes } from 'lucide-react';  // 使用轻量图标表达操作。
import { NavLink, useLocation, useNavigate } from 'react-router-dom';  // 匹配路由并处理页面导航。
import { ModelSettings } from '@/features/models/ModelSettings';  // 引入 @/features/models/ModelSettings 提供的能力。

const sections = [{ path: '/settings', label: '模型', icon: Boxes }];  // 计算或保存 sections。

export function SettingsLayout() {  // 声明 SettingsLayout 的调用入口及其输入约定。
  const navigate = useNavigate();  // 从 Hook 取得并跟踪 navigate。
  const state = useLocation().state as { returnTo?: string } | null;  // 从 Hook 取得并跟踪上一步的运行快照。
  // 从工作台打开时恢复原路径，直接打开设置则回首页。
  const returnTo = state?.returnTo ?? '/';  // 计算或保存 returnTo。
  return (  // 返回当前状态下的组件内容。
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-white sm:flex-row">{/* 用容器组织本组内容和布局。 */}
      <aside aria-label="设置侧栏" className="flex shrink-0 items-center gap-3 border-b border-slate-200/85 bg-slate-50/90 px-3 py-2.5 sm:w-60 sm:flex-col sm:items-stretch sm:gap-4 sm:border-r sm:border-b-0 sm:px-4 sm:py-6">{/* 渲染 aside 组件或元素。 */}
        <button /* 显示可操作按钮。 */
          type="button" /* 设置声明控件语义或载荷类型。 */
          onClick={() => navigate(returnTo, { replace: true })} /* 记录在用户点击时触发动作。 */
          className="flex shrink-0 items-center gap-2 rounded-xl px-2.5 py-2 text-sm font-medium text-slate-600 transition-colors hover:bg-slate-200/60 hover:text-slate-950 focus-visible:ring-2 focus-visible:ring-blue-500/35 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <ArrowLeft aria-hidden="true" className="h-4 w-4" />{/* 渲染 ArrowLeft 组件或元素。 */}
          返回工作台{/* 呈现当前控件的可见文本或子项。 */}
        </button>{/* 结束 button 对应的界面区域。 */}
        <div className="hidden px-2.5 pt-2 text-lg font-semibold tracking-tight text-slate-900 sm:block">工作台设置</div>{/* 用容器组织本组内容和布局。 */}
        {/* 新设置模块加入 sections 便可复用同一导航和当前页样式。 */}
        <nav aria-label="设置菜单" className="space-y-1">{/* 渲染 nav 组件或元素。 */}
          {sections.map(({ path, label, icon: Icon }) => (  // 补全当前数据结构或表达式的这一项。
            <NavLink /* 渲染 NavLink 组件或元素。 */
              key={path} /* 设置保持列表项在刷新和排序后的身份。 */
              to={path} /* 提供 to 的值或类型约束。 */
              end /* 补全当前数据结构或表达式的这一项。 */
              className={({ isActive }) => `flex gap-2.5 rounded-xl px-3 py-2 text-sm font-medium transition-all ${isActive ? 'bg-blue-50 text-blue-700 ring-1 ring-blue-200/80' : 'text-slate-600 hover:bg-slate-200/55 hover:text-slate-900'}`} /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <Icon aria-hidden="true" className="h-4 w-4 self-center" />{/* 渲染 Icon 组件或元素。 */}
              {label}{/* 将表达式计算的值放入当前界面区域。 */}
            </NavLink>  // 结束 NavLink 对应的界面区域。
          ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </nav>{/* 结束 nav 对应的界面区域。 */}
      </aside>{/* 结束 aside 对应的界面区域。 */}
      <ModelSettings />{/* 渲染 ModelSettings 组件或元素。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
