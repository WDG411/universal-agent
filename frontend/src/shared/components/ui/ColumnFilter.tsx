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
            'size-6 shrink-0 rounded text-on-surface-variant hover:bg-surface-container-high hover:text-on-surface',
            (open || selected.length > 0) && 'bg-primary/12 text-primary',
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
          className="z-50 w-44 max-w-[calc(100vw-1.5rem)] rounded-xl border border-outline-variant bg-surface-container-lowest p-2 text-left shadow-float outline-none dark:bg-surface-container-low"
        >
          <fieldset className="max-h-56 space-y-0.5 overflow-y-auto">
            <legend className="sr-only">{label}</legend>
            {options.map((option) => (
              <label key={option.value} className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-xs text-on-surface hover:bg-surface-container">
                <input
                  type="checkbox"
                  className="size-3.5 accent-primary"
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
          <div className="mt-2 flex items-center justify-between border-t border-outline-variant pt-2">
            <Button size="sm" variant="ghost" onClick={() => apply([])}>重置</Button>
            <Button size="sm" onClick={() => apply(draft)}>确定</Button>
          </div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
