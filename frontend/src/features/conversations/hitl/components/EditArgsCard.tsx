// 允许用户检查并编辑图节点参数，校验 JSON 后发送 edit 决策。

import { useState } from 'react';  // 使用 React 的状态和生命周期能力。
import { Check, FilePenLine, X } from 'lucide-react';  // 使用轻量图标表达操作。
import { motion } from 'motion/react';  // 为界面状态转换提供动画。
import type { JsonObject } from '@/protocol/events';  // 复用前后端互通的数据契约。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import type { HitlCardProps } from './ApprovalCard';  // 引入 ./ApprovalCard 提供的能力。

export function EditArgsCard({ interrupt, disabled, onSubmit }: HitlCardProps) {  // 声明 EditArgsCard 的调用入口及其输入约定。
  const [draft, setDraft] = useState(() => JSON.stringify(interrupt.payload, null, 2));  // 从 Hook 取得并跟踪 draft。
  const [parseError, setParseError] = useState<string | null>(null);  // 从 Hook 取得并跟踪 parseError。

  // 先验证 JSON 参数，合法后才产生人工编辑决定。
  function handleConfirm() {  // 声明 handleConfirm 的调用入口及其输入约定。
    try {  // 执行可能失败的操作并进入相应清理或恢复分支。
      const parsed = JSON.parse(draft) as JsonObject;  // 计算或保存 parsed。
      if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {  // 仅在当前条件满足时执行后续逻辑。
        setParseError('必须是 JSON 对象');  // 执行 setParseError，更新或消费当前数据。
        return;  // 补全当前数据结构或表达式的这一项。
      }  // 结束或衔接当前声明、表达式或组件参数。
      setParseError(null);  // 执行 setParseError，更新或消费当前数据。
      onSubmit({ action: 'edit', data: parsed });  // 执行 onSubmit，更新或消费当前数据。
    } catch {  // 补全当前数据结构或表达式的这一项。
      setParseError('JSON 格式无效，请检查后重试');  // 执行 setParseError，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <motion.div /* 渲染 motion.div 组件或元素。 */
      initial={{ opacity: 0, y: 14, scale: 0.99 }} /* 提供 initial 的值或类型约束。 */
      animate={{ opacity: 1, y: 0, scale: 1 }} /* 提供 animate 的值或类型约束。 */
      exit={{ opacity: 0, y: 8, scale: 0.99 }} /* 提供 exit 的值或类型约束。 */
      transition={{ type: 'spring', stiffness: 420, damping: 32 }} /* 提供 transition 的值或类型约束。 */
      className="overflow-hidden rounded-2xl border border-zinc-200/90 bg-white shadow-[0_8px_32px_rgba(0,0,0,0.07)]" /* 设置保持组件基础样式并合并局部样式。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      <div className="flex items-center justify-between border-b border-zinc-100 bg-zinc-50/80 px-4 py-2.5">{/* 用容器组织本组内容和布局。 */}
        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          <div className="flex h-6 w-6 items-center justify-center rounded-lg bg-zinc-900 text-white">{/* 用容器组织本组内容和布局。 */}
            <FilePenLine className="h-3.5 w-3.5" />{/* 渲染 FilePenLine 组件或元素。 */}
          </div>{/* 结束 div 对应的界面区域。 */}
          <span className="text-xs font-semibold tracking-tight text-zinc-900">{/* 渲染行内文字或图标。 */}
            {interrupt.title}{/* 将表达式计算的值放入当前界面区域。 */}
          </span>{/* 结束 span 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        <span className="rounded-full border border-zinc-200 bg-white px-2 py-0.5 text-[10px] font-semibold text-zinc-600">{/* 渲染行内文字或图标。 */}
          参数修订{/* 呈现当前控件的可见文本或子项。 */}
        </span>{/* 结束 span 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      <div className="p-4">{/* 用容器组织本组内容和布局。 */}
        {interrupt.description && (  // 补全当前数据结构或表达式的这一项。
          <p className="mb-3 text-[13px] leading-relaxed text-zinc-600">{interrupt.description}</p>  // 呈现说明或提示文本。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <textarea /* 渲染 textarea 组件或元素。 */
          value={draft} /* 设置控件的当前值。 */
          onChange={(e) => setDraft(e.target.value)} /* 设置输入值变化时更新上层状态。 */
          rows={5} /* 提供 rows 的值或类型约束。 */
          disabled={disabled} /* 设置当前是否禁止交互。 */
          className="mb-2.5 w-full rounded-xl border border-zinc-200 bg-zinc-900 p-3 font-mono text-xs leading-relaxed text-zinc-100 focus:border-zinc-500 focus:outline-none" /* 记录保持组件基础样式并合并局部样式。 */
        />{/* 结束或衔接当前声明、表达式或组件参数。 */}
        {parseError && <p className="mb-2.5 text-xs text-red-600">{parseError}</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
        <div className="flex items-center justify-end gap-2">{/* 用容器组织本组内容和布局。 */}
          <Button /* 渲染 Button 组件或元素。 */
            size="sm" /* 提供 size 的值或类型约束。 */
            variant="outline" /* 提供 variant 的值或类型约束。 */
            disabled={disabled} /* 设置当前是否禁止交互。 */
            onClick={() => onSubmit({ action: 'reject', reason: '用户取消修订' })} /* 记录在用户点击时触发动作。 */
            className="h-9 rounded-xl px-3.5" /* 设置保持组件基础样式并合并局部样式。 */
          >{/* 结束或衔接当前声明、表达式或组件参数。 */}
            <X className="h-3.5 w-3.5" />{/* 渲染 X 组件或元素。 */}
            取消{/* 呈现当前控件的可见文本或子项。 */}
          </Button>{/* 结束 Button 对应的界面区域。 */}
          <Button size="sm" disabled={disabled} onClick={handleConfirm} className="h-9 rounded-xl px-4">{/* 渲染 Button 组件或元素。 */}
            <Check className="h-3.5 w-3.5" />{/* 渲染 Check 组件或元素。 */}
            应用修订并继续{/* 呈现当前控件的可见文本或子项。 */}
          </Button>{/* 结束 Button 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
    </motion.div>  // 结束 motion.div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
