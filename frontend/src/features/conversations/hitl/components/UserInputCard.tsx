// 按中断载荷显示可选项或自由输入，将选择和补充说明交回同一轮执行。

import { useEffect, useRef, useState } from 'react';
import { ArrowUp, Check, CornerDownLeft, PencilLine, Sparkles } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import type { HitlCardProps } from './ApprovalCard';

function extractOptions(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((item): item is string => typeof item === 'string' && item.trim().length > 0);
}

export function UserInputCard({ interrupt, disabled, onSubmit }: HitlCardProps) {
  const options = extractOptions(interrupt.payload.options);
  const isMultiSelect = interrupt.payload.multi_select === true;

  const [selected, setSelected] = useState<string[]>([]);
  const [showCustomInput, setShowCustomInput] = useState(options.length === 0);
  const [customText, setCustomText] = useState('');
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (showCustomInput) {
      inputRef.current?.focus();
    }
  }, [showCustomInput]);

  useEffect(() => {
    if (disabled || options.length === 0) return;

    function handleKeyDown(event: KeyboardEvent) {
      const target = event.target as HTMLElement | null;
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')) {
        return;
      }
      const num = Number(event.key);
      if (num >= 1 && num <= Math.min(options.length, 9)) {
        event.preventDefault();
        const picked = options[num - 1];
        if (isMultiSelect) {
          setSelected((prev) =>
            prev.includes(picked) ? prev.filter((item) => item !== picked) : [...prev, picked],
          );
        } else {
          onSubmit({ action: 'input', data: { selected: [picked], text: picked } });
        }
      }
    }

    window.addEventListener('keydown', handleKeyDown);
    return () => window.removeEventListener('keydown', handleKeyDown);
  }, [disabled, isMultiSelect, onSubmit, options]);

  function toggleOption(opt: string) {
    setSelected((prev) =>
      prev.includes(opt) ? prev.filter((item) => item !== opt) : [...prev, opt],
    );
  }

  function handleOptionClick(opt: string) {
    if (disabled) return;
    if (isMultiSelect) {
      toggleOption(opt);
      return;
    }
    onSubmit({
      action: 'input',
      data: { selected: [opt], text: opt },
    });
  }

  function handleSubmit() {
    if (disabled) return;
    const trimmed = customText.trim();
    if (isMultiSelect) {
      if (selected.length === 0 && !trimmed) return;
      onSubmit({
        action: 'input',
        data: { selected, text: trimmed },
      });
      return;
    }

    if (!trimmed) return;
    onSubmit({
      action: 'input',
      data: { text: trimmed },
    });
  }

  const canSubmit = isMultiSelect
    ? selected.length > 0 || customText.trim().length > 0
    : customText.trim().length > 0;

  return (
    <motion.div
      initial={{ opacity: 0, y: 14, scale: 0.99 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      exit={{ opacity: 0, y: 8, scale: 0.99 }}
      transition={{ type: 'spring', stiffness: 420, damping: 32 }}
      className="overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest shadow-float ring-1 ring-primary/12 dark:bg-surface-container-low"
    >
      <div className="flex items-center justify-between border-b border-outline-variant bg-surface-container-low px-4 py-2.5 dark:bg-surface-container">
        <div className="flex items-center gap-2">
          <span className="relative flex h-2 w-2">
            <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-primary opacity-75" />
            <span className="relative inline-flex h-2 w-2 rounded-full bg-primary" />
          </span>
          <Sparkles className="h-3.5 w-3.5 text-primary" />
          <span className="font-headline text-xs font-semibold tracking-tight text-on-surface">
            {interrupt.title}
          </span>
        </div>

        <div className="flex items-center gap-2">
          {options.length > 0 && (
            <span className="hidden font-mono text-[10px] text-on-surface-variant sm:inline">
              按 1-{Math.min(options.length, 9)} 快选
            </span>
          )}
          <span className="rounded-full bg-primary/14 px-2 py-0.5 text-[10px] font-semibold text-primary">
            {isMultiSelect ? '多选' : '单选 / 输入'}
          </span>
        </div>
      </div>

      <div className="p-4">
        {interrupt.description && (
          <p className="mb-3.5 text-[14px] font-medium leading-relaxed text-on-surface">
            {interrupt.description}
          </p>
        )}

        {options.length > 0 && (
          <div className="space-y-1.5">
            {options.map((opt, idx) => {
              const isChecked = selected.includes(opt);
              return (
                <motion.button
                  key={opt}
                  type="button"
                  disabled={disabled}
                  whileHover={{ x: 2 }}
                  whileTap={{ scale: 0.995 }}
                  onClick={() => handleOptionClick(opt)}
                  className={cn(
                    'group flex w-full cursor-pointer items-center justify-between rounded-xl border px-3 py-2.5 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-50',
                    isChecked
                      ? 'border-primary/60 bg-primary/10'
                      : 'border-outline-variant bg-surface-container-lowest hover:border-outline hover:bg-surface-container-low dark:bg-surface-container',
                  )}
                >
                  <div className="flex items-center gap-3">
                    {isMultiSelect ? (
                      <span
                        className={cn(
                          'flex h-4 w-4 shrink-0 items-center justify-center rounded-[5px] border transition-colors',
                          isChecked
                            ? 'border-primary bg-primary text-on-primary'
                            : 'border-outline bg-surface-container-lowest group-hover:border-primary dark:bg-surface-container',
                        )}
                      >
                        {isChecked && <Check className="h-3 w-3 stroke-[2.5]" />}
                      </span>
                    ) : (
                      <kbd className="flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md border border-outline-variant bg-surface-container px-1 font-mono text-[11px] font-medium text-on-surface-variant transition-colors group-hover:border-primary/40 group-hover:bg-primary/10 group-hover:text-primary">
                        {idx + 1}
                      </kbd>
                    )}
                    <span className="text-[13.5px] font-medium text-on-surface">
                      {opt}
                    </span>
                  </div>

                  {!isMultiSelect && (
                    <span className="flex items-center gap-1 text-[11px] text-primary opacity-0 transition-opacity group-hover:opacity-100">
                      <span>选择</span>
                      <CornerDownLeft className="h-3 w-3" />
                    </span>
                  )}
                </motion.button>
              );
            })}

            {!showCustomInput && (
              <button
                type="button"
                disabled={disabled}
                onClick={() => setShowCustomInput(true)}
                className="flex w-full cursor-pointer items-center gap-3 rounded-xl border border-dashed border-outline-variant px-3 py-2 text-left text-xs font-medium text-on-surface-variant transition-colors hover:border-outline hover:bg-surface-container-low hover:text-on-surface"
              >
                <PencilLine className="h-3.5 w-3.5 text-on-surface-variant" />
                <span>{isMultiSelect ? '补充自定义说明...' : '其他意见（自由输入）...'}</span>
              </button>
            )}
          </div>
        )}

        <AnimatePresence initial={false}>
          {showCustomInput && (
            <motion.div
              initial={{ opacity: 0, height: 0 }}
              animate={{ opacity: 1, height: 'auto' }}
              exit={{ opacity: 0, height: 0 }}
              transition={{ duration: 0.16 }}
              className="overflow-hidden"
            >
              <div
                className={cn(
                  'flex items-center gap-2 rounded-xl border border-outline-variant bg-surface-container-low px-3 py-1.5 transition-all focus-within:border-primary focus-within:bg-surface-container-lowest focus-within:ring-2 focus-within:ring-primary/15 dark:bg-surface-container',
                  options.length > 0 && 'mt-2.5',
                )}
              >
                <input
                  ref={inputRef}
                  value={customText}
                  onChange={(e) => setCustomText(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.nativeEvent.isComposing) return;
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      handleSubmit();
                    }
                  }}
                  disabled={disabled}
                  placeholder={
                    isMultiSelect ? '补充你的具体要求或偏好...' : '直接输入你的意见，按 Enter 提交...'
                  }
                  className="h-8 flex-1 bg-transparent text-sm text-on-surface placeholder:text-on-surface-variant/65 focus:outline-none"
                />
                {!isMultiSelect && (
                  <button
                    type="button"
                    disabled={disabled || !canSubmit}
                    onClick={handleSubmit}
                    title="提交意见"
                    className="flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded-full bg-primary text-on-primary transition-all hover:bg-primary-container active:scale-95 disabled:cursor-not-allowed disabled:bg-surface-container-high disabled:text-on-surface-variant/50"
                  >
                    <ArrowUp className="h-3.5 w-3.5" />
                  </button>
                )}
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        {isMultiSelect && (
          <div className="mt-3.5 flex items-center justify-between border-t border-outline-variant pt-3">
            <span className="text-xs text-on-surface-variant">
              {selected.length > 0 ? `已选择 ${selected.length} 项` : '请勾选至少一项或补充意见'}
            </span>
            <Button
              size="sm"
              disabled={disabled || !canSubmit}
              onClick={handleSubmit}
              className="h-8 px-4"
            >
              <span>确认并继续</span>
              <ArrowUp className="h-3.5 w-3.5" />
            </Button>
          </div>
        )}
      </div>
    </motion.div>
  );
}
