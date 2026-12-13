import { useState } from 'react';
import * as Popover from '@radix-ui/react-popover';
import { Filter } from 'lucide-react';
import { cn } from '@/shared/lib/cn';
import { Button } from './Button';

export interface ColumnFilterOption {
  value: string;
  label: string;
}

export interface TableColumnFilter<T> {
  column: string;
  label: string;
  options: readonly ColumnFilterOption[];
  valueOf?: (row: T) => string;
  valuesOf?: (row: T) => readonly string[];
}

export function ColumnFilter({ label, options, selected, onChange }: {
  label: string;
  options: readonly ColumnFilterOption[];
  selected: string[];
  onChange: (value: string[]) => void;
}) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<string[]>([]);

  function apply(next: string[]) {
    onChange(next);
    setOpen(false);
  }

  return (
    <Popover.Root open={open} onOpenChange={(next) => {
      if (next) setDraft(selected);
      setOpen(next);
    }}>
      <Popover.Trigger asChild>
        <Button
          variant="ghost"
          size="icon"
          aria-label={`筛选${label}`}
          title={selected.length ? `已筛选${label}` : `筛选${label}`}
          className={cn(
            'size-6 shrink-0 rounded text-slate-400 hover:bg-slate-200/60 hover:text-slate-800',
            (open || selected.length > 0) && 'bg-blue-50 text-blue-700',
          )}
        >
          <Filter aria-hidden="true" className="size-3" />
        </Button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          align="center"
          sideOffset={6}
          collisionPadding={12}
          aria-label={`筛选${label}`}
          className="z-50 w-44 max-w-[calc(100vw-1.5rem)] rounded-xl border border-slate-200 bg-white p-2 text-left shadow-lg outline-none"
        >
          <fieldset className="max-h-56 space-y-0.5 overflow-y-auto">
            <legend className="sr-only">{label}</legend>
            {options.map((option) => (
              <label key={option.value} className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-xs text-slate-700 hover:bg-slate-50">
                <input
                  type="checkbox"
                  className="size-3.5 accent-blue-600"
                  checked={draft.includes(option.value)}
                  onChange={(event) => {
                    const checked = event.target.checked;
                    setDraft((values) => checked ? [...values, option.value] : values.filter((value) => value !== option.value));
                  }}
                />
                <span className="truncate">{option.label}</span>
              </label>
            ))}
          </fieldset>
          <div className="mt-2 flex items-center justify-between border-t border-slate-100 pt-2">
            <Button size="sm" variant="ghost" onClick={() => apply([])}>重置</Button>
            <Button size="sm" onClick={() => apply(draft)}>确定</Button>
          </div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
