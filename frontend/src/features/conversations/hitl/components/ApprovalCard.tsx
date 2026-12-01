// 收集授权或拒绝决定，交由服务端恢复到对应人工等待位置。

import { useState } from 'react';  // 使用 React 的状态和生命周期能力。
import { Check, ChevronDown, ChevronRight, ShieldAlert, X } from 'lucide-react';  // 使用轻量图标表达操作。
import { motion } from 'motion/react';  // 为界面状态转换提供动画。
import type { InterruptPayload, ResumeDecision } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { Input } from '@/shared/components/ui/Input';  // 引入 @/shared/components/ui/Input 提供的能力。

export interface HitlCardProps {  // 定义 HitlCardProps 所使用的字段或可选类型。
  interrupt: InterruptPayload;  // 提供 interrupt 的值或类型约束。
  disabled?: boolean;  // 记录当前是否禁止交互。
  onSubmit: (decision: ResumeDecision) => void;  // 记录用户提交表单时执行保存或发送。
}  // 结束或衔接当前声明、表达式或组件参数。

export function ApprovalCard({ interrupt, disabled, onSubmit }: HitlCardProps) {  // 声明 ApprovalCard 的调用入口及其输入约定。
  const [reason, setReason] = useState('');  // 从 Hook 取得并跟踪 reason。
  const [showDetails, setShowDetails] = useState(false);  // 从 Hook 取得并跟踪 showDetails。

  const payloadEntries = Object.entries(interrupt.payload).filter(([k]) => k !== 'question');  // 计算或保存 payloadEntries。

  return (  // 返回当前状态下的组件内容。
    <motion.div /* 渲染 motion.div 组件或元素。 */
      initial={{ opacity: 0, y: 14, scale: 0.99 }} /* 提供 initial 的值或类型约束。 */
      animate={{ opacity: 1, y: 0, scale: 1 }} /* 提供 animate 的值或类型约束。 */
      exit={{ opacity: 0, y: 8, scale: 0.99 }} /* 提供 exit 的值或类型约束。 */
      transition={{ type: 'spring', stiffness: 420, damping: 32 }} /* 提供 transition 的值或类型约束。 */
      className="overflow-hidden rounded-2xl border border-zinc-200/90 bg-white shadow-[0_8px_32px_rgba(0,0,0,0.07)] ring-1 ring-amber-500/15" /* 设置保持组件基础样式并合并局部样式。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      <div className="flex items-center justify-between border-b border-zinc-100 bg-amber-50/50 px-4 py-2.5">{/* 用容器组织本组内容和布局。 */}
        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          <div className="flex h-6 w-6 items-center justify-center rounded-lg bg-amber-500 text-white">{/* 用容器组织本组内容和布局。 */}
            <ShieldAlert className="h-3.5 w-3.5" />{/* 渲染 ShieldAlert 组件或元素。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
          <span className="text-xs font-semibold tracking-tight text-zinc-900">{/* 渲染行内文字或图标。 */}
            {interrupt.title}{/* 将表达式计算的值放入当前界面区域。 */}
          </span>{/* 结束 span 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        <span className="rounded-full border border-amber-200 bg-amber-50 px-2 py-0.5 text-[10px] font-semibold text-amber-700">{/* 渲染行内文字或图标。 */}
          操作确认{/* 呈现当前控件的可见文本或子项。 */}
        </span>{/* 结束 span 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      <div className="p-4">{/* 用容器组织本组内容和布局。 */}
        {interrupt.description && (  // 补全当前数据结构或表达式的这一项。
          <p className="mb-3 text-[13.5px] leading-relaxed text-zinc-800">{/* 呈现说明或提示文本。 */}
            {interrupt.description}{/* 将表达式计算的值放入当前界面区域。 */}
          </p>  // 结束 p 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        {payloadEntries.length > 0 && (  // 补全当前数据结构或表达式的这一项。
          <div className="mb-3">{/* 用容器组织本组内容和布局。 */}
            <button /* 显示可操作按钮。 */
              type="button" /* 设置声明控件语义或载荷类型。 */
              onClick={() => setShowDetails((prev) => !prev)} /* 设置在用户点击时触发动作。 */
              className="mb-1.5 inline-flex items-center gap-1 text-[11px] font-medium text-zinc-500 hover:text-zinc-800 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              {showDetails ? (  // 补全当前数据结构或表达式的这一项。
                <ChevronDown className="h-3.5 w-3.5" />  // 渲染 ChevronDown 组件或元素。
              ) : (  // 补全当前数据结构或表达式的这一项。
                <ChevronRight className="h-3.5 w-3.5" />  // 渲染 ChevronRight 组件或元素。
              )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <span>查看附加参数</span>{/* 渲染行内文字或图标。 */}
            </button>{/* 结束 button 对应的界面区域。 */}
            {showDetails && (  // 补全当前数据结构或表达式的这一项。
              <pre className="max-h-40 overflow-auto rounded-xl border border-zinc-200 bg-zinc-900 p-3 font-mono text-[11px] text-zinc-100">{/* 渲染 pre 组件或元素。 */}
                {JSON.stringify(interrupt.payload, null, 2)}{/* 将表达式计算的值放入当前界面区域。 */}
              </pre>  // 结束 pre 对应的界面区域。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </div>  // 结束 div 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">{/* 用容器组织本组内容和布局。 */}
          <Input /* 渲染 Input 组件或元素。 */
            value={reason} /* 设置控件的当前值。 */
            onChange={(e) => setReason(e.target.value)} /* 设置输入值变化时更新上层状态。 */
            placeholder="可选：填写备注或拒绝理由..." /* 提供 placeholder 的值或类型约束。 */
            disabled={disabled} /* 设置当前是否禁止交互。 */
            className="h-9 flex-1 rounded-xl text-xs" /* 设置保持组件基础样式并合并局部样式。 */
          />{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <div className="flex shrink-0 items-center justify-end gap-2">{/* 用容器组织本组内容和布局。 */}
            <Button /* 渲染 Button 组件或元素。 */
              size="sm" /* 提供 size 的值或类型约束。 */
              variant="outline" /* 提供 variant 的值或类型约束。 */
              disabled={disabled} /* 设置当前是否禁止交互。 */
              onClick={() => onSubmit({ action: 'reject', reason: reason.trim() || null })} /* 记录在用户点击时触发动作。 */
              className="h-9 rounded-xl border-red-200 px-3.5 text-red-600 hover:border-red-300 hover:bg-red-50" /* 记录保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <X className="h-3.5 w-3.5" />{/* 渲染 X 组件或元素。 */}
              拒绝{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
            <Button /* 渲染 Button 组件或元素。 */
              size="sm" /* 提供 size 的值或类型约束。 */
              disabled={disabled} /* 设置当前是否禁止交互。 */
              onClick={() => onSubmit({ action: 'approve', reason: reason.trim() || null })} /* 记录在用户点击时触发动作。 */
              className="h-9 rounded-xl px-4" /* 设置保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <Check className="h-3.5 w-3.5" />{/* 渲染 Check 组件或元素。 */}
              同意继续{/* 呈现当前控件的可见文本或子项。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
    </motion.div>  // 结束 motion.div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
