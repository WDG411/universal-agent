// 受控开关。checked 来自调用方的业务状态，提交由调用方接管。

import * as SwitchPrimitive from '@radix-ui/react-switch';  // 借用无障碍控件基元及其交互语义。
import { cn } from '@/shared/lib/cn';  // 引入 @/shared/lib/cn 提供的能力。

export interface SwitchProps {  // 定义 SwitchProps 所使用的字段或可选类型。
  checked: boolean;  // 提供 checked 的值或类型约束。
  onCheckedChange: (checked: boolean) => void;  // 将 onCheckedChange 交给此控件处理交互。
  disabled?: boolean;  // 记录当前是否禁止交互。
  className?: string;  // 记录保持组件基础样式并合并局部样式。
}  // 结束或衔接当前声明、表达式或组件参数。

export function Switch({ checked, onCheckedChange, disabled, className }: SwitchProps) {  // 声明 Switch 的调用入口及其输入约定。
  return (  // 返回当前状态下的组件内容。
    <SwitchPrimitive.Root /* 渲染 SwitchPrimitive.Root 组件或元素。 */
      checked={checked} /* 提供 checked 的值或类型约束。 */
      onCheckedChange={onCheckedChange} /* 将 onCheckedChange 交给此控件处理交互。 */
      disabled={disabled} /* 设置当前是否禁止交互。 */
      className={cn(  // 设置保持组件基础样式并合并局部样式。
        'peer inline-flex h-5 w-9 shrink-0 items-center rounded-full border-2 border-transparent transition-colors cursor-pointer',  // 使用这段固定文本、标签或类名。
        'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-blue-500/30 disabled:cursor-not-allowed disabled:opacity-50',  // 提供 focus-visible 的值或类型约束。
        checked ? 'bg-blue-600' : 'bg-slate-200',  // 补全当前数据结构或表达式的这一项。
        className,  // 补全当前数据结构或表达式的这一项。
      )} /* 结束或衔接当前声明、表达式或组件参数。 */
    >{/* 结束或衔接当前声明、表达式或组件参数。 */}
      <SwitchPrimitive.Thumb /* 渲染 SwitchPrimitive.Thumb 组件或元素。 */
        className={cn(  // 设置保持组件基础样式并合并局部样式。
          'pointer-events-none block h-4 w-4 rounded-full bg-white shadow-xs transition-transform',  // 使用这段固定文本、标签或类名。
          checked ? 'translate-x-4' : 'translate-x-0',  // 补全当前数据结构或表达式的这一项。
        )} /* 结束或衔接当前声明、表达式或组件参数。 */
      />{/* 结束或衔接当前声明、表达式或组件参数。 */}
    </SwitchPrimitive.Root>  // 结束 SwitchPrimitive.Root 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
