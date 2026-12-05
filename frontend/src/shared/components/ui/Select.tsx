// 和 Radix 原语配合呈现受控选项，兼顾桌面端与移动端视口边界保护及全站统一品牌蓝主题。

import * as SelectPrimitive from '@radix-ui/react-select';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from '@/shared/lib/cn';

export interface SelectOption {
  value: string;
  label: string;
  description?: string;
}

interface SelectProps {
  id?: string;
  value: string;
  onValueChange: (value: string) => void;
  options: SelectOption[];
  placeholder?: string;
  disabled?: boolean;
  ariaLabel?: string;
  ariaDescribedBy?: string;
  className?: string;
}

export function Select({
  id,
  value,
  onValueChange,
  options,
  placeholder = '请选择',
  disabled,
  ariaLabel,
  ariaDescribedBy,
  className,
}: SelectProps) {
  return (
    <SelectPrimitive.Root value={value} onValueChange={onValueChange} disabled={disabled}>
      <SelectPrimitive.Trigger
        id={id}
        aria-label={ariaLabel}
        aria-describedby={ariaDescribedBy}
        className={cn(
          'flex h-9 w-full cursor-pointer items-center justify-between gap-2 rounded-xl border border-slate-200/90 bg-white px-3 text-xs font-medium text-slate-900 shadow-[0_1px_2px_rgba(15,23,42,0.02)] transition-all outline-none hover:border-slate-300 focus:border-[#1D4ED8] focus:ring-3 focus:ring-[#1D4ED8]/15 disabled:cursor-not-allowed disabled:opacity-50',
          className,
        )}
      >
        <span className="truncate">
          <SelectPrimitive.Value placeholder={placeholder} />
        </span>
        <SelectPrimitive.Icon className="shrink-0">
          <ChevronDown className="h-3.5 w-3.5 text-slate-400" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>

      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          position="popper"
          sideOffset={6}
          collisionPadding={12}
          className="z-50 max-w-[calc(100vw-1.5rem)] min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-xl border border-slate-200/90 bg-white p-1 shadow-[0_14px_34px_rgba(15,23,42,0.12)]"
        >
          <SelectPrimitive.Viewport className="max-h-[min(18rem,50dvh)] overflow-y-auto">
            {options.map((opt) => (
              <SelectPrimitive.Item
                key={opt.value}
                value={opt.value}
                className="relative flex cursor-pointer items-center justify-between rounded-lg py-2 pr-8 pl-2.5 text-xs text-slate-800 transition-colors outline-none select-none data-[highlighted]:bg-[#EFF6FF] data-[highlighted]:text-[#1D4ED8] data-[state=checked]:bg-[#EFF6FF]/75 data-[state=checked]:font-semibold data-[state=checked]:text-[#1D4ED8]"
              >
                <div className="min-w-0 truncate">
                  <SelectPrimitive.ItemText>{opt.label}</SelectPrimitive.ItemText>
                  {opt.description && (
                    <div className="mt-0.5 text-[11px] font-normal text-slate-500">
                      {opt.description}
                    </div>
                  )}
                </div>
                <SelectPrimitive.ItemIndicator className="absolute right-2.5 flex items-center">
                  <Check className="h-3.5 w-3.5 text-[#1D4ED8]" />
                </SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}
