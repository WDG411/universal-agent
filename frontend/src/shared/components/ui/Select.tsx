// 和 Radix 原语配合呈现受控选项，采用暖纸面/暖炭黑与暖陶土语义令牌，兼顾移动端视口保护。

import { useRef, useState } from 'react';
import * as SelectPrimitive from '@radix-ui/react-select';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from '@/shared/lib/cn';

export interface SelectOption {
  value: string;
  label: string;
  badge?: string;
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

const TOUCH_REOPEN_GUARD_MS = 260;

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
  const [open, setOpen] = useState(false);
  const lastClosedAtRef = useRef(0);
  const selectedOption = options.find((opt) => opt.value === value);

  function handleOpenChange(nextOpen: boolean) {
    if (!nextOpen) {
      lastClosedAtRef.current = performance.now();
      setOpen(false);
      return;
    }
    if (performance.now() - lastClosedAtRef.current < TOUCH_REOPEN_GUARD_MS) {
      return;
    }
    setOpen(true);
  }

  return (
    <SelectPrimitive.Root
      open={open}
      onOpenChange={handleOpenChange}
      value={value}
      onValueChange={onValueChange}
      disabled={disabled}
    >
      <SelectPrimitive.Trigger
        id={id}
        aria-label={ariaLabel}
        aria-describedby={ariaDescribedBy}
        className={cn(
          'flex h-9 w-full cursor-pointer items-center justify-between gap-2 rounded-xl border border-outline-variant bg-surface-container-lowest px-3 text-xs font-medium text-on-surface shadow-subtle transition-all outline-none hover:border-outline focus:border-primary focus:ring-3 focus:ring-primary/15 disabled:cursor-not-allowed disabled:opacity-50',
          className,
        )}
      >
        <span className="flex min-w-0 items-center gap-1.5">
          <span className="truncate">
            <SelectPrimitive.Value placeholder={placeholder} />
          </span>
          {selectedOption?.badge && (
            <span className="shrink-0 rounded bg-surface-container px-1.5 py-0.5 text-[11px] font-medium leading-none text-on-surface-variant">
              {selectedOption.badge}
            </span>
          )}
        </span>
        <SelectPrimitive.Icon className="shrink-0">
          <ChevronDown className="h-3.5 w-3.5 text-on-surface-variant" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>

      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          position="popper"
          sideOffset={6}
          collisionPadding={12}
          className="z-50 w-[var(--radix-select-trigger-width)] max-w-[calc(100vw-1.5rem)] min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-xl border border-outline-variant bg-surface-container-lowest p-1 shadow-float dark:bg-surface-container-low"
        >
          <SelectPrimitive.Viewport className="max-h-[min(18rem,50dvh)] overflow-y-auto">
            {options.map((opt) => (
              <SelectPrimitive.Item
                key={opt.value}
                value={opt.value}
                className="relative flex cursor-pointer items-center justify-between rounded-lg py-2 pr-8 pl-2.5 text-xs text-on-surface transition-colors outline-none select-none data-[highlighted]:bg-primary/10 data-[highlighted]:text-primary data-[state=checked]:bg-primary/12 data-[state=checked]:font-semibold data-[state=checked]:text-primary"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <span className="truncate">
                      <SelectPrimitive.ItemText>{opt.label}</SelectPrimitive.ItemText>
                    </span>
                    {opt.badge && (
                      <span className="shrink-0 rounded bg-surface-container px-1.5 py-0.5 text-[11px] font-medium leading-none text-on-surface-variant">
                        {opt.badge}
                      </span>
                    )}
                  </div>
                  {opt.description && (
                    <div className="mt-0.5 text-[11px] leading-snug font-normal whitespace-normal break-words text-on-surface-variant">
                      {opt.description}
                    </div>
                  )}
                </div>
                <SelectPrimitive.ItemIndicator className="absolute right-2.5 flex items-center">
                  <Check className="h-3.5 w-3.5 text-primary" />
                </SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}
