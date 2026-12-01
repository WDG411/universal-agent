// 按中断载荷显示可选项或自由输入，将选择和补充说明交回同一轮执行。

import { useEffect, useRef, useState } from 'react';
import { ArrowUp, Check, CornerDownLeft, PencilLine, Sparkles } from 'lucide-react';
import { AnimatePresence, motion } from 'motion/react';
import { Button } from '@/shared/components/ui/Button';
import { cn } from '@/shared/lib/cn';
import type { HitlCardProps } from './ApprovalCard';

// 从可扩展 JSON 载荷安全取得可用的字符串选项。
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

  // 支持键盘数字键 1~9 快速选择（当焦点不在输入框内时生效）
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

  // 按中断配置应用单选或多选交互。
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

  // 将已选选项与补充文字组合为同一份 input 决策。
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
      className="overflow-hidden rounded-2xl border border-zinc-200/90 bg-white shadow-[0_8px_32px_rgba(0,0,0,0.07)] ring-1 ring-indigo-500/10"
    >
      {/* 顶部标题栏 */}
      <div className="flex items-center justify-between border-b border-zinc-100 bg-zinc-50/80 px-4 py-2.5">
        <div className="flex items-center gap-2">
          <span className="relative flex h-2 w-2">
            <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-indigo-400 opacity-75" />
            <span className="relative inline-flex h-2 w-2 rounded-full bg-indigo-600" />
          </span>
          <Sparkles className="h-3.5 w-3.5 text-indigo-600" />
          <span className="text-xs font-semibold tracking-tight text-zinc-900">
            {interrupt.title}
          </span>
        </div>

        <div className="flex items-center gap-2">
          {options.length > 0 && (
            <span className="hidden font-mono text-[10px] text-zinc-400 sm:inline">
              按 1-{Math.min(options.length, 9)} 快选
            </span>
          )}
          <span className="rounded-full bg-indigo-50 px-2 py-0.5 text-[10px] font-semibold text-indigo-700">
            {isMultiSelect ? '多选' : '单选 / 输入'}
          </span>
        </div>
      </div>

      {/* 问题正文与选项列表 */}
      <div className="p-4">
        {interrupt.description && (
          <p className="mb-3.5 text-[14px] font-medium leading-relaxed text-zinc-900">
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
                    'group flex w-full items-center justify-between rounded-xl border px-3 py-2.5 text-left transition-colors disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer',
                    isChecked
                      ? 'border-indigo-500/70 bg-indigo-50/70'
                      : 'border-zinc-200/80 bg-white hover:border-zinc-300 hover:bg-zinc-50/80',
                  )}
                >
                  <div className="flex items-center gap-3">
                    {isMultiSelect ? (
                      <span
                        className={cn(
                          'flex h-4 w-4 shrink-0 items-center justify-center rounded-[5px] border transition-colors',
                          isChecked
                            ? 'border-indigo-600 bg-indigo-600 text-white'
                            : 'border-zinc-300 bg-white group-hover:border-zinc-400',
                        )}
                      >
                        {isChecked && <Check className="h-3 w-3 stroke-[2.5]" />}
                      </span>
                    ) : (
                      <kbd className="flex h-5 min-w-5 shrink-0 items-center justify-center rounded-md border border-zinc-200 bg-zinc-50 px-1 font-mono text-[11px] font-medium text-zinc-500 transition-colors group-hover:border-zinc-300 group-hover:bg-white group-hover:text-zinc-900">
                        {idx + 1}
                      </kbd>
                    )}
                    <span className="text-[13.5px] font-medium text-zinc-800 group-hover:text-zinc-950">
                      {opt}
                    </span>
                  </div>

                  {!isMultiSelect && (
                    <span className="flex items-center gap-1 text-[11px] text-zinc-400 opacity-0 transition-opacity group-hover:opacity-100">
                      <span>选择</span>
                      <CornerDownLeft className="h-3 w-3" />
                    </span>
                  )}
                </motion.button>
              );
            })}

            {/* Antigravity / Codex 风格的“其他意见”展开行 */}
            {!showCustomInput && (
              <button
                type="button"
                disabled={disabled}
                onClick={() => setShowCustomInput(true)}
                className="flex w-full items-center gap-3 rounded-xl border border-dashed border-zinc-200 px-3 py-2 text-left text-xs font-medium text-zinc-500 transition-colors hover:border-zinc-300 hover:bg-zinc-50 hover:text-zinc-800 cursor-pointer"
              >
                <PencilLine className="h-3.5 w-3.5 text-zinc-400" />
                <span>{isMultiSelect ? '补充自定义说明...' : '其他意见（自由输入）...'}</span>
              </button>
            )}
          </div>
        )}

        {/* 展开后的自定义输入框 */}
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
                  'flex items-center gap-2 rounded-xl border border-zinc-300 bg-zinc-50/60 px-3 py-1.5 transition-all focus-within:border-zinc-500 focus-within:bg-white focus-within:ring-2 focus-within:ring-zinc-900/5',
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
                  className="h-8 flex-1 bg-transparent text-sm text-zinc-900 placeholder:text-zinc-400 focus:outline-none"
                />
                {!isMultiSelect && (
                  <button
                    type="button"
                    disabled={disabled || !canSubmit}
                    onClick={handleSubmit}
                    title="提交意见"
                    className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-zinc-900 text-white transition-all hover:bg-zinc-700 active:scale-95 disabled:cursor-not-allowed disabled:bg-zinc-200 disabled:text-zinc-400 cursor-pointer"
                  >
                    <ArrowUp className="h-3.5 w-3.5" />
                  </button>
                )}
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        {/* 多选模式底部提交栏 */}
        {isMultiSelect && (
          <div className="mt-3.5 flex items-center justify-between border-t border-zinc-100 pt-3">
            <span className="text-xs text-zinc-500">
              {selected.length > 0 ? `已选择 ${selected.length} 项` : '请勾选至少一项或补充意见'}
            </span>
            <Button
              size="sm"
              disabled={disabled || !canSubmit}
              onClick={handleSubmit}
              className="h-8 rounded-xl px-4"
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
