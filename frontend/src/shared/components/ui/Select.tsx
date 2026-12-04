// 和 Radix 原语配合呈现受控选项，为模型与参数配置复用。

import * as SelectPrimitive from '@radix-ui/react-select';  // 借用无障碍控件基元及其交互语义。
import { Check, ChevronDown } from 'lucide-react';  // 使用轻量图标表达操作。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

export interface SelectOption {  // 定义 SelectOption 所使用的字段或可选类型。
  value: string;  // 记录控件的当前值。
  label: string;  // 提供 label 的值或类型约束。
  description?: string;  // 记录补充控件或业务信息的说明。
}  // 结束或衔接当前声明、表达式或组件参数。

interface SelectProps {  // 定义 SelectProps 所使用的字段或可选类型。
  id?: string;
  value: string;  // 记录控件的当前值。
  onValueChange: (value: string) => void;  // 将 onValueChange 交给此控件处理交互。
  options: SelectOption[];  // 记录供用户选择的选项。
  placeholder?: string;  // 提供 placeholder 的值或类型约束。
  disabled?: boolean;  // 记录当前是否禁止交互。
  ariaLabel?: string;
  ariaDescribedBy?: string;
  className?: string;  // 记录保持组件基础样式并合并局部样式。
}  // 结束或衔接当前声明、表达式或组件参数。

export function Select({  // 声明 Select 的调用入口及其输入约定。
  id,
  value,  // 补全当前数据结构或表达式的这一项。
  onValueChange,  // 补全当前数据结构或表达式的这一项。
  options,  // 补全当前数据结构或表达式的这一项。
  placeholder = '请选择',  // 提供 placeholder 的值或类型约束。
  disabled,  // 补全当前数据结构或表达式的这一项。
  ariaLabel,
  ariaDescribedBy,
  className,  // 补全当前数据结构或表达式的这一项。
}: SelectProps) {  // 补全当前数据结构或表达式的这一项。
  return (  // 返回当前状态下的组件内容。
    <SelectPrimitive.Root value={value} onValueChange={onValueChange} disabled={disabled}>{/* 渲染 SelectPrimitive.Root 组件或元素。 */}
      <SelectPrimitive.Trigger /* 渲染 SelectPrimitive.Trigger 组件或元素。 */
        id={id}
        aria-label={ariaLabel}
        aria-describedby={ariaDescribedBy}
        className={cn(  // 设置保持组件基础样式并合并局部样式。
          'flex h-9 w-full items-center justify-between gap-2 rounded-xl border border-slate-200/90 bg-white px-3 text-xs font-medium text-slate-900 shadow-[0_1px_2px_rgba(15,23,42,0.02)] transition-all outline-none hover:border-slate-300 focus:border-blue-500 focus:ring-3 focus:ring-blue-500/12 disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer',  // 使用这段固定文本、标签或类名。
          className,  // 补全当前数据结构或表达式的这一项。
        )} /* 结束或衔接当前声明、表达式或组件参数。 */
      >{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <span className="truncate">
          <SelectPrimitive.Value placeholder={placeholder} />{/* 渲染 SelectPrimitive.Value 组件或元素。 */}
        </span>
        <SelectPrimitive.Icon className="shrink-0">{/* 渲染 SelectPrimitive.Icon 组件或元素。 */}
          <ChevronDown className="h-3.5 w-3.5 text-slate-400" />{/* 渲染 ChevronDown 组件或元素。 */}
        </SelectPrimitive.Icon>{/* 结束 SelectPrimitive.Icon 对应的界面区域。 */}
      </SelectPrimitive.Trigger>{/* 结束 SelectPrimitive.Trigger 对应的界面区域。 */}

      <SelectPrimitive.Portal>{/* 渲染 SelectPrimitive.Portal 组件或元素。 */}
        <SelectPrimitive.Content /* 渲染 SelectPrimitive.Content 组件或元素。 */
          position="popper" /* 提供 position 的值或类型约束。 */
          sideOffset={6} /* 提供 sideOffset 的值或类型约束。 */
          className="z-50 min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-xl border border-slate-200/90 bg-white p-1 shadow-[0_14px_34px_rgba(15,23,42,0.12)]" /* 设置保持组件基础样式并合并局部样式。 */
        >{/* 结束或衔接当前声明、表达式或组件参数。 */}
          <SelectPrimitive.Viewport className="max-h-72 overflow-y-auto">{/* 渲染 SelectPrimitive.Viewport 组件或元素。 */}
            {options.map((opt) => (  // 补全当前数据结构或表达式的这一项。
              <SelectPrimitive.Item /* 渲染 SelectPrimitive.Item 组件或元素。 */
                key={opt.value} /* 设置保持列表项在刷新和排序后的身份。 */
                value={opt.value} /* 设置控件的当前值。 */
                className="relative flex items-center justify-between rounded-lg py-2 pr-8 pl-2.5 text-xs text-slate-800 outline-none select-none data-[highlighted]:bg-slate-100 data-[state=checked]:font-semibold data-[state=checked]:text-blue-700 cursor-pointer" /* 记录保持组件基础样式并合并局部样式。 */
              >{/* 结束或衔接当前声明、表达式或组件参数。 */}
                <div className="min-w-0 truncate">{/* 用容器组织本组内容和布局。 */}
                  <SelectPrimitive.ItemText>{opt.label}</SelectPrimitive.ItemText>{/* 渲染 SelectPrimitive.ItemText 组件或元素。 */}
                  {opt.description && (  // 补全当前数据结构或表达式的这一项。
                    <div className="mt-0.5 text-[11px] font-normal text-slate-500">{/* 用容器组织本组内容和布局。 */}
                      {opt.description}{/* 将表达式计算的值放入当前界面区域。 */}
                    </div>  // 结束 div 对应的界面区域。
                  )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
                </div>{/* 结束 div 对应的界面区域。 */}
                <SelectPrimitive.ItemIndicator className="absolute right-2.5 flex items-center">{/* 渲染 SelectPrimitive.ItemIndicator 组件或元素。 */}
                  <Check className="h-3.5 w-3.5 text-blue-600" />{/* 渲染 Check 组件或元素。 */}
                </SelectPrimitive.ItemIndicator>{/* 结束 SelectPrimitive.ItemIndicator 对应的界面区域。 */}
              </SelectPrimitive.Item>  // 结束 SelectPrimitive.Item 对应的界面区域。
            ))}{/* 结束或衔接当前声明、表达式或组件参数。 */}
          </SelectPrimitive.Viewport>{/* 结束 SelectPrimitive.Viewport 对应的界面区域。 */}
        </SelectPrimitive.Content>{/* 结束 SelectPrimitive.Content 对应的界面区域。 */}
      </SelectPrimitive.Portal>{/* 结束 SelectPrimitive.Portal 对应的界面区域。 */}
    </SelectPrimitive.Root>  // 结束 SelectPrimitive.Root 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
