// 按中断载荷显示可选项或自由输入，将选择和补充说明交回同一轮执行。

import { useEffect, useRef, useState } from 'react';  // 使用 React 的状态和生命周期能力。
import { ArrowUp, Check, CornerDownLeft, PencilLine, Sparkles } from 'lucide-react';  // 使用轻量图标表达操作。
import { AnimatePresence, motion } from 'motion/react';  // 为界面状态转换提供动画。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。
import type { HitlCardProps } from './ApprovalCard';  // 引入 ./ApprovalCard 提供的能力。

// 从可扩展 JSON 载荷安全取得可用的字符串选项。
function extractOptions(raw: unknown): string[] {  // 声明 extractOptions 的调用入口及其输入约定。
  if (!Array.isArray(raw)) return [];  // 仅在当前条件满足时执行后续逻辑。
  return raw.filter((item): item is string => typeof item === 'string' && item.trim().length > 0);  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export function UserInputCard({ interrupt, disabled, onSubmit }: HitlCardProps) {  // 声明 UserInputCard 的调用入口及其输入约定。
  const options = extractOptions(interrupt.payload.options);  // 计算或保存供用户选择的选项。
  const isMultiSelect = interrupt.payload.multi_select === true;  // 计算或保存 isMultiSelect。

  const [selected, setSelected] = useState<string[]>([]);  // 从 Hook 取得并跟踪 selected。
  const [showCustomInput, setShowCustomInput] = useState(options.length === 0);  // 从 Hook 取得并跟踪 showCustomInput。
  const [customText, setCustomText] = useState('');  // 从 Hook 取得并跟踪 customText。
  const inputRef = useRef<HTMLInputElement | null>(null);  // 从 Hook 取得并跟踪 inputRef。

  useEffect(() => {  // 执行 useEffect，更新或消费当前数据。
    if (showCustomInput) {  // 仅在当前条件满足时执行后续逻辑。
      inputRef.current?.focus();  // 补全当前数据结构或表达式的这一项。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }, [showCustomInput]);  // 补全当前数据结构或表达式的这一项。

  // 支持键盘数字键 1~9 快速选择（当焦点不在输入框内时生效）
  useEffect(() => {  // 执行 useEffect，更新或消费当前数据。
    if (disabled || options.length === 0) return;  // 仅在当前条件满足时执行后续逻辑。

    function handleKeyDown(event: KeyboardEvent) {  // 声明 handleKeyDown 的调用入口及其输入约定。
      const target = event.target as HTMLElement | null;  // 计算或保存配置代理实际连接的后端地址。
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')) {  // 仅在当前条件满足时执行后续逻辑。
        return;  // 补全当前数据结构或表达式的这一项。
      }  // 结束或衔接当前声明、表达式或组件参数。
      const num = Number(event.key);  // 计算或保存 num。
      if (num >= 1 && num <= Math.min(options.length, 9)) {  // 仅在当前条件满足时执行后续逻辑。
        event.preventDefault();  // 执行 event.preventDefault，更新或消费当前数据。
        const picked = options[num - 1];  // 计算或保存 picked。
        if (isMultiSelect) {  // 仅在当前条件满足时执行后续逻辑。
          setSelected((prev) =>  // 执行 setSelected，更新或消费当前数据。
            prev.includes(picked) ? prev.filter((item) => item !== picked) : [...prev, picked],  // 执行 prev.includes，更新或消费当前数据。
          );  // 结束或衔接当前声明、表达式或组件参数。
        } else {  // 前面的条件未满足时处理替代路径。
          onSubmit({ action: 'input', data: { selected: [picked], text: picked } });  // 执行 onSubmit，更新或消费当前数据。
        }  // 结束或衔接当前声明、表达式或组件参数。
      }  // 结束或衔接当前声明、表达式或组件参数。
    }  // 结束或衔接当前声明、表达式或组件参数。

    window.addEventListener('keydown', handleKeyDown);  // 执行 window.addEventListener，更新或消费当前数据。
    return () => window.removeEventListener('keydown', handleKeyDown);  // 以当前分支的结果结束本步骤。
  }, [disabled, isMultiSelect, onSubmit, options]);  // 补全当前数据结构或表达式的这一项。

  function toggleOption(opt: string) {  // 声明 toggleOption 的调用入口及其输入约定。
    setSelected((prev) =>  // 执行 setSelected，更新或消费当前数据。
      prev.includes(opt) ? prev.filter((item) => item !== opt) : [...prev, opt],  // 执行 prev.includes，更新或消费当前数据。
    );  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  // 按中断配置应用单选或多选交互。
  function handleOptionClick(opt: string) {  // 声明 handleOptionClick 的调用入口及其输入约定。
    if (disabled) return;  // 仅在当前条件满足时执行后续逻辑。
    if (isMultiSelect) {  // 仅在当前条件满足时执行后续逻辑。
      toggleOption(opt);  // 执行 toggleOption，更新或消费当前数据。
      return;  // 补全当前数据结构或表达式的这一项。
    }  // 结束或衔接当前声明、表达式或组件参数。
    onSubmit({  // 执行 onSubmit，更新或消费当前数据。
      action: 'input',  // 提供 action 的值或类型约束。
      data: { selected: [opt], text: opt },  // 提供 data 的值或类型约束。
    });  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  // 将已选选项与补充文字组合为同一份 input 决策。
  function handleSubmit() {  // 声明 handleSubmit 的调用入口及其输入约定。
    if (disabled) return;  // 仅在当前条件满足时执行后续逻辑。
    const trimmed = customText.trim();  // 计算或保存 trimmed。
    if (isMultiSelect) {  // 仅在当前条件满足时执行后续逻辑。
      if (selected.length === 0 && !trimmed) return;  // 仅在当前条件满足时执行后续逻辑。
      onSubmit({  // 执行 onSubmit，更新或消费当前数据。
        action: 'input',  // 提供 action 的值或类型约束。
        data: { selected, text: trimmed },  // 提供 data 的值或类型约束。
      });  // 结束或衔接当前声明、表达式或组件参数。
      return;  // 补全当前数据结构或表达式的这一项。
    }  // 结束或衔接当前声明、表达式或组件参数。

    if (!trimmed) return;  // 仅在当前条件满足时执行后续逻辑。
    onSubmit({  // 执行 onSubmit，更新或消费当前数据。
      action: 'input',  // 提供 action 的值或类型约束。
      data: { text: trimmed },  // 提供 data 的值或类型约束。
    });  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  const canSubmit = isMultiSelect  // 计算或保存 canSubmit。
    ? selected.length > 0 || customText.trim().length > 0  // 补全当前数据结构或表达式的这一项。
    : customText.trim().length > 0;  // 补全当前数据结构或表达式的这一项。

  return (  // 返回当前状态下的组件内容。
    <motion.div /* 渲染 motion.div 组件或元素。 */
      initial={{ opacity: 0, y: 14, scale: 0.99 }} /* 提供 initial 的值或类型约束。 */
      animate={{ opacity: 1, y: 0, scale: 1 }} /* 提供 animate 的值或类型约束。 */
      exit={{ opacity: 0, y: 8, scale: 0.99 }} /* 提供 exit 的值或类型约束。 */
      transition={{ type: 'spring', stiffness: 420, damping: 32 }} /* 提供 transition 的值或类型约束。 */
      className="overflow-hidden rounded-2xl border border-zinc-200/90 bg-white shadow-[0_8px_32px_rgba(0,0,0,0.07)] ring-1 ring-indigo-500/10" /* 设置保持组件基础样式并合并局部样式。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      {/* 顶部标题栏 */}
      <div className="flex items-center justify-between border-b border-zinc-100 bg-zinc-50/80 px-4 py-2.5">{/* 用容器组织本组内容和布局。 */}
        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          <span className="relative flex h-2 w-2">{/* 渲染行内文字或图标。 */}
            <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-indigo-400 opacity-75" />{/* 渲染行内文字或图标。 */}
            <span className="relative inline-flex h-2 w-2 rounded-full bg-indigo-600" />{/* 渲染行内文字或图标。 */}
          </span>{/* 结束 span 对应的界面区域。 */}
          <Sparkles className="h-3.5 w-3.5 text-indigo-600" />{/* 渲染 Sparkles 组件或元素。 */}
          <span className="text-xs font-semibold tracking-tight text-zinc-900">{/* 渲染行内文字或图标。 */}
            {interrupt.title}{/* 将表达式计算的值放入当前界面区域。 */}
          </span>{/* 结束 span 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}

        <div className="flex items-center gap-2">{/* 用容器组织本组内容和布局。 */}
          {options.length > 0 && (  // 补全当前数据结构或表达式的这一项。
            <span className="hidden font-mono text-[10px] text-zinc-400 sm:inline">{/* 渲染行内文字或图标。 */}
              按 1-{Math.min(options.length, 9)} 快选{/* 呈现当前控件的可见文本或子项。 */}
            </span>  // 结束 span 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <span className="rounded-full bg-indigo-50 px-2 py-0.5 text-[10px] font-semibold text-indigo-700">{/* 渲染行内文字或图标。 */}
            {isMultiSelect ? '多选' : '单选 / 输入'}{/* 将表达式计算的值放入当前界面区域。 */}
          </span>{/* 结束 span 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </div>{/* 结束 div 对应的界面区域。 */}

      {/* 问题正文与选项列表 */}
      <div className="p-4">{/* 用容器组织本组内容和布局。 */}
        {interrupt.description && (  // 补全当前数据结构或表达式的这一项。
          <p className="mb-3.5 text-[14px] font-medium leading-relaxed text-zinc-900">{/* 呈现说明或提示文本。 */}
            {interrupt.description}{/* 将表达式计算的值放入当前界面区域。 */}
          </p>  // 结束 p 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        {options.length > 0 && (  // 补全当前数据结构或表达式的这一项。
          <div className="space-y-1.5">{/* 用容器组织本组内容和布局。 */}
            {options.map((opt, idx) => {  // 补全当前数据结构或表达式的这一项。
              const isChecked = selected.includes(opt);  // 计算或保存 isChecked。
              return (  // 返回当前状态下的组件内容。
                <motion.button /* 渲染 motion.button 组件或元素。 */
                  key={opt} /* 设置保持列表项在刷新和排序后的身份。 */
                  type="button" /* 设置声明控件语义或载荷类型。 */
                  disabled={disabled} /* 设置当前是否禁止交互。 */
                  whileHover={{ x: 2 }} /* 提供 whileHover 的值或类型约束。 */
                  whileTap={{ scale: 0.995 }} /* 提供 whileTap 的值或类型约束。 */
                  onClick={() => handleOptionClick(opt)} /* 设置在用户点击时触发动作。 */
                  className={cn(  // 设置保持组件基础样式并合并局部样式。
                    'group flex w-full items-center justify-between rounded-xl border px-3 py-2.5 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer',  // 使用这段固定文本、标签或类名。
                    isChecked  // 补全当前数据结构或表达式的这一项。
                      ? 'border-indigo-500/70 bg-indigo-50/70'  // 补全当前数据结构或表达式的这一项。
                      : 'border-zinc-200/80 bg-white hover:border-zinc-300 hover:bg-zinc-50/80',  // 补全当前数据结构或表达式的这一项。
                  )} /* 结束或衔接当前声明、表达式或组件参数。 */
                >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                  <div className="flex items-center gap-3">{/* 用容器组织本组内容和布局。 */}
                    {isMultiSelect ? (  // 补全当前数据结构或表达式的这一项。
                      <span /* 渲染行内文字或图标。 */
                        className={cn(  // 设置保持组件基础样式并合并局部样式。
                          'flex h-4 w-4 shrink-0 items-center justify-center rounded-[5px] border transition-colors',  // 使用这段固定文本、标签或类名。
                          isChecked  // 补全当前数据结构或表达式的这一项。
                            ? 'border-indigo-600 bg-indigo-600 text-white'  // 补全当前数据结构或表达式的这一项。
                            : 'border-zinc-300 bg-white group-hover:border-zinc-400',  // 补全当前数据结构或表达式的这一项。
                        )} /* 结束或衔接当前声明、表达式或组件参数。 */
                      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                        {isChecked && <Check className="h-3 w-3 stroke-[2.5]" />}{/* 仅在相应状态成立时显示这部分内容。 */}
                      </span>  // 结束 span 对应的界面区域。
                    ) : (  // 补全当前数据结构或表达式的这一项。
                      <kbd className="flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md border border-zinc-200 bg-zinc-50 px-1 font-mono text-[11px] font-medium text-zinc-500 transition-colors group-hover:border-zinc-300 group-hover:bg-white group-hover:text-zinc-900">{/* 渲染 kbd 组件或元素。 */}
                        {idx + 1}{/* 将表达式计算的值放入当前界面区域。 */}
                      </kbd>  // 结束 kbd 对应的界面区域。
                    )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    <span className="text-[13.5px] font-medium text-zinc-800 group-hover:text-zinc-950">{/* 渲染行内文字或图标。 */}
                      {opt}{/* 将表达式计算的值放入当前界面区域。 */}
                    </span>{/* 结束 span 对应的界面区域。 */}
                  </div>{/* 结束 div 对应的界面区域。 */}

                  {!isMultiSelect && (  // 补全当前数据结构或表达式的这一项。
                    <span className="flex items-center gap-1 text-[11px] text-zinc-400 opacity-0 transition-opacity group-hover:opacity-100">{/* 渲染行内文字或图标。 */}
                      <span>选择</span>{/* 渲染行内文字或图标。 */}
                      <CornerDownLeft className="h-3 w-3" />{/* 渲染 CornerDownLeft 组件或元素。 */}
                    </span>  // 结束 span 对应的界面区域。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                </motion.button>  // 结束 motion.button 对应的界面区域。
              );  // 结束或衔接当前声明、表达式或组件参数。
            })}{/* 结束或衔接当前声明、表达式或组件参数。 */}

            {/* Antigravity / Codex 风格的“其他意见”展开行 */}
            {!showCustomInput && (  // 补全当前数据结构或表达式的这一项。
              <button /* 显示可操作按钮。 */
                type="button" /* 设置声明控件语义或载荷类型。 */
                disabled={disabled} /* 设置当前是否禁止交互。 */
                onClick={() => setShowCustomInput(true)} /* 设置在用户点击时触发动作。 */
                className="flex w-full items-center gap-3 rounded-xl border border-dashed border-zinc-200 px-3 py-2 text-left text-xs font-medium text-zinc-500 transition-colors hover:border-zinc-300 hover:bg-zinc-50 hover:text-zinc-800 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <PencilLine className="h-3.5 w-3.5 text-zinc-400" />{/* 渲染 PencilLine 组件或元素。 */}
                <span>{isMultiSelect ? '补充自定义说明...' : '其他意见（自由输入）...'}</span>{/* 渲染行内文字或图标。 */}
              </button>  // 结束 button 对应的界面区域。
            )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </div>  // 结束 div 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}

        {/* 展开后的自定义输入框 */}
        <AnimatePresence initial={false}>{/* 渲染 AnimatePresence 组件或元素。 */}
          {showCustomInput && (  // 补全当前数据结构或表达式的这一项。
            <motion.div /* 渲染 motion.div 组件或元素。 */
              initial={{ opacity: 0, height: 0 }} /* 提供 initial 的值或类型约束。 */
              animate={{ opacity: 1, height: 'auto' }} /* 提供 animate 的值或类型约束。 */
              exit={{ opacity: 0, height: 0 }} /* 提供 exit 的值或类型约束。 */
              transition={{ duration: 0.16 }} /* 提供 transition 的值或类型约束。 */
              className="overflow-hidden" /* 设置保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <div /* 用容器组织本组内容和布局。 */
                className={cn(  // 设置保持组件基础样式并合并局部样式。
                  'flex items-center gap-2 rounded-xl border border-zinc-300 bg-zinc-50/60 px-3 py-1.5 transition-all focus-within:border-zinc-500 focus-within:bg-white focus-within:ring-2 focus-within:ring-zinc-900/5',  // 使用这段固定文本、标签或类名。
                  options.length > 0 && 'mt-2.5',  // 补全当前数据结构或表达式的这一项。
                )} /* 结束或衔接当前声明、表达式或组件参数。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <input /* 渲染 input 组件或元素。 */
                  ref={inputRef} /* 设置让调用方取得底层 DOM 或组件引用。 */
                  value={customText} /* 设置控件的当前值。 */
                  onChange={(e) => setCustomText(e.target.value)} /* 设置输入值变化时更新上层状态。 */
                  onKeyDown={(e) => {  // 将 onKeyDown 交给此控件处理交互。
                    if (e.nativeEvent.isComposing) return;  // 仅在当前条件满足时执行后续逻辑。
                    if (e.key === 'Enter') {  // 仅在当前条件满足时执行后续逻辑。
                      e.preventDefault();  // 执行 e.preventDefault，更新或消费当前数据。
                      handleSubmit();  // 执行 handleSubmit，更新或消费当前数据。
                    }  // 结束或衔接当前声明、表达式或组件参数。
                  }} /* 结束或衔接当前声明、表达式或组件参数。 */
                  disabled={disabled} /* 设置当前是否禁止交互。 */
                  placeholder={  // 提供 placeholder 的值或类型约束。
                    isMultiSelect ? '补充你的具体要求或偏好...' : '直接输入你的意见，按 Enter 提交...'  // 补全当前数据结构或表达式的这一项。
                  } /* 结束或衔接当前声明、表达式或组件参数。 */
                  className="h-8 flex-1 bg-transparent text-sm text-zinc-900 placeholder:text-zinc-400 focus:outline-none" /* 记录保持组件基础样式并合并局部样式。 */
                />{/* 结束或衔接当前声明、表达式或组件参数。 */}
                {!isMultiSelect && (  // 补全当前数据结构或表达式的这一项。
                  <button /* 显示可操作按钮。 */
                    type="button" /* 设置声明控件语义或载荷类型。 */
                    disabled={disabled || !canSubmit} /* 设置当前是否禁止交互。 */
                    onClick={handleSubmit} /* 设置在用户点击时触发动作。 */
                    title="提交意见" /* 设置用于标题或弹窗的简短名称。 */
                    className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-zinc-900 text-white transition-all hover:bg-zinc-700 active:scale-95 disabled:cursor-not-allowed disabled:bg-zinc-200 disabled:text-zinc-400 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
                  >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                    <ArrowUp className="h-3.5 w-3.5" />{/* 渲染 ArrowUp 组件或元素。 */}
                  </button>  // 结束 button 对应的界面区域。
                )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
              </div>{/* 结束 div 对应的界面区域。 */}
            </motion.div>  // 结束 motion.div 对应的界面区域。
          )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        </AnimatePresence>{/* 结束 AnimatePresence 对应的界面区域。 */}

        {/* 多选模式底部提交栏 */}
        {isMultiSelect && (  // 补全当前数据结构或表达式的这一项。
          <div className="mt-3.5 flex items-center justify-between border-t border-zinc-100 pt-3">{/* 用容器组织本组内容和布局。 */}
            <span className="text-xs text-zinc-500">{/* 渲染行内文字或图标。 */}
              {selected.length > 0 ? `已选择 ${selected.length} 项` : '请勾选至少一项或补充意见'}{/* 将表达式计算的值放入当前界面区域。 */}
            </span>{/* 结束 span 对应的界面区域。 */}
            <Button /* 渲染 Button 组件或元素。 */
              size="sm" /* 提供 size 的值或类型约束。 */
              disabled={disabled || !canSubmit} /* 设置当前是否禁止交互。 */
              onClick={handleSubmit} /* 设置在用户点击时触发动作。 */
              className="h-8 rounded-xl px-4" /* 设置保持组件基础样式并合并局部样式。 */
            >{/* 结束或衔接当前声明、表达式或组件参数。 */}
              <span>确认并继续</span>{/* 渲染行内文字或图标。 */}
              <ArrowUp className="h-3.5 w-3.5" />{/* 渲染 ArrowUp 组件或元素。 */}
            </Button>{/* 结束 Button 对应的界面区域。 */}
          </div>  // 结束 div 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
      </div>{/* 结束 div 对应的界面区域。 */}
    </motion.div>  // 结束 motion.div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
