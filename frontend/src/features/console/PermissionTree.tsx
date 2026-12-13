import { useMemo, useState } from 'react';
import { Check, ChevronDown, ChevronRight, ChevronsDownUp, ChevronsUpDown, Lock, Minus } from 'lucide-react';
import type { PermissionItem } from '@/protocol/api';
import { cn } from '@/shared/lib/cn';

interface PermissionTreeProps {
  permissions: PermissionItem[];
  selected: string[];
  lockedCodes?: ReadonlySet<string>;
  onChange: (next: string[]) => void;
}

const GROUP_ORDER = ['控制台入口', '用户管理', '角色管理', '接口管理', '邮箱管理', '公告管理', '系统治理'];
const byText = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

function TreeCheckbox({
  state,
  disabled,
  ariaLabel,
  onToggle,
}: {
  state: 'checked' | 'indeterminate' | 'unchecked';
  disabled?: boolean;
  ariaLabel: string;
  onToggle: () => void;
}) {
  return (
    <button
      type="button"
      role="checkbox"
      aria-label={ariaLabel}
      aria-checked={state === 'indeterminate' ? 'mixed' : state === 'checked'}
      disabled={disabled}
      onClick={onToggle}
      className={cn(
        'inline-flex size-4 shrink-0 items-center justify-center rounded border transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#1D4ED8]/30',
        state !== 'unchecked'
          ? 'border-[#1D4ED8] bg-[#1D4ED8] text-white'
          : 'border-[#CBD5E1] bg-white hover:border-[#94A3B8]',
        disabled ? 'cursor-not-allowed opacity-55' : 'cursor-pointer',
      )}
    >
      {state === 'checked' && <Check aria-hidden="true" className="size-3 stroke-[2.75]" />}
      {state === 'indeterminate' && <Minus aria-hidden="true" className="size-3 stroke-[2.75]" />}
    </button>
  );
}

export function PermissionTree({ permissions, selected, lockedCodes, onChange }: PermissionTreeProps) {
  const groups = useMemo(() => {
    const map = new Map<string, PermissionItem[]>();
    for (const perm of permissions) {
      const list = map.get(perm.group) ?? [];
      list.push(perm);
      map.set(perm.group, list);
    }
    return Array.from(map.entries()).sort(([a], [b]) => {
      const ia = GROUP_ORDER.indexOf(a);
      const ib = GROUP_ORDER.indexOf(b);
      if (ia !== -1 && ib !== -1) return ia - ib;
      if (ia !== -1) return -1;
      if (ib !== -1) return 1;
      return byText.compare(a, b);
    });
  }, [permissions]);

  const [expanded, setExpanded] = useState<Record<string, boolean>>(() =>
    Object.fromEntries(groups.map(([group], idx) => [group, idx < 2])),
  );

  const selectedSet = useMemo(() => new Set(selected), [selected]);
  const allExpanded = groups.length > 0 && groups.every(([group]) => Boolean(expanded[group]));

  function toggleAllExpand() {
    const next = !allExpanded;
    setExpanded(Object.fromEntries(groups.map(([group]) => [group, next])));
  }

  function toggleExpand(group: string) {
    setExpanded((prev) => ({ ...prev, [group]: !prev[group] }));
  }

  function toggleGroup(items: PermissionItem[]) {
    const codes = items.map((item) => item.code);
    const allChecked = codes.every((c) => selectedSet.has(c));
    if (allChecked) {
      onChange(selected.filter((c) => !codes.includes(c) || Boolean(lockedCodes?.has(c))));
    } else {
      onChange(Array.from(new Set([...selected, ...codes])));
    }
  }

  function toggleLeaf(code: string) {
    if (lockedCodes?.has(code)) return;
    if (selectedSet.has(code)) {
      onChange(selected.filter((c) => c !== code));
    } else {
      onChange([...selected, code]);
    }
  }

  return (
    <div className="overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
      <div className="flex items-center justify-between border-b border-[#E2E8F0] bg-[#F8FAFC] px-3 py-2">
        <div className="flex items-center gap-2">
          <span className="text-xs font-semibold text-[#334155]">权限树</span>
          <span className="rounded-full bg-[#EFF6FF] px-2 py-0.5 font-mono text-[11px] font-medium text-[#1D4ED8]">
            {selected.length} / {permissions.length}
          </span>
        </div>
        <button
          type="button"
          onClick={toggleAllExpand}
          className="inline-flex cursor-pointer items-center gap-1 rounded-md px-2 py-1 text-[11px] font-medium text-[#475569] transition-colors hover:bg-[#E2E8F0]/60 hover:text-[#0F172A]"
        >
          {allExpanded ? (
            <>
              <ChevronsDownUp aria-hidden="true" className="size-3" />
              全部收起
            </>
          ) : (
            <>
              <ChevronsUpDown aria-hidden="true" className="size-3" />
              全部展开
            </>
          )}
        </button>
      </div>

      <div className="max-h-64 divide-y divide-[#F1F5F9] overflow-y-auto px-2 py-1.5">
        {groups.map(([group, items]) => {
          const isOpen = Boolean(expanded[group]);
          const checkedCount = items.filter((item) => selectedSet.has(item.code)).length;
          const groupState: 'checked' | 'indeterminate' | 'unchecked' =
            checkedCount === 0
              ? 'unchecked'
              : checkedCount === items.length
                ? 'checked'
                : 'indeterminate';
          const allLocked = items.every((item) => lockedCodes?.has(item.code));

          return (
            <div key={group} className="py-1">
              <div className="flex items-center gap-1.5 rounded-lg px-1.5 py-1.5 transition-colors hover:bg-[#F8FAFC]">
                <button
                  type="button"
                  aria-label={isOpen ? `收起${group}` : `展开${group}`}
                  aria-expanded={isOpen}
                  onClick={() => toggleExpand(group)}
                  className="inline-flex size-5 shrink-0 cursor-pointer items-center justify-center rounded text-[#64748B] transition-colors hover:bg-[#E2E8F0]/70 hover:text-[#0F172A]"
                >
                  {isOpen ? (
                    <ChevronDown aria-hidden="true" className="size-3.5" />
                  ) : (
                    <ChevronRight aria-hidden="true" className="size-3.5" />
                  )}
                </button>
                <TreeCheckbox
                  state={groupState}
                  disabled={allLocked && groupState === 'checked'}
                  ariaLabel={`全选${group}`}
                  onToggle={() => toggleGroup(items)}
                />
                <button
                  type="button"
                  onClick={() => toggleExpand(group)}
                  className="flex min-w-0 flex-1 cursor-pointer items-center justify-between gap-2 text-left"
                >
                  <span className="truncate text-xs font-semibold text-[#0F172A]">{group}</span>
                  <span className="shrink-0 font-mono text-[11px] text-[#64748B]">
                    {checkedCount}/{items.length}
                  </span>
                </button>
              </div>

              {isOpen && (
                <div className="mt-0.5 ml-4 space-y-0.5 border-l border-[#E2E8F0] pl-3">
                  {items.map((perm) => {
                    const isChecked = selectedSet.has(perm.code);
                    const isLocked = Boolean(lockedCodes?.has(perm.code));
                    return (
                      <div
                        key={perm.code}
                        className={cn(
                          'flex items-center justify-between gap-2 rounded-md px-2 py-1.5 text-xs transition-colors',
                          isLocked ? 'opacity-80' : 'hover:bg-[#F8FAFC]',
                        )}
                      >
                        <div className="flex min-w-0 items-center gap-2">
                          <TreeCheckbox
                            state={isChecked ? 'checked' : 'unchecked'}
                            disabled={isLocked}
                            ariaLabel={perm.description || perm.code}
                            onToggle={() => toggleLeaf(perm.code)}
                          />
                          <button
                            type="button"
                            disabled={isLocked}
                            onClick={() => toggleLeaf(perm.code)}
                            className={cn(
                              'flex min-w-0 items-center gap-1.5 text-left',
                              isLocked ? 'cursor-not-allowed' : 'cursor-pointer',
                            )}
                          >
                            <span className="truncate text-xs text-[#1E293B]">{perm.description || perm.code}</span>
                            {isLocked && (
                              <Lock aria-hidden="true" className="size-3 shrink-0 text-[#1D4ED8]" />
                            )}
                          </button>
                        </div>
                        <span className="hidden shrink-0 rounded bg-[#F1F5F9] px-1.5 py-0.5 font-mono text-[10px] text-[#64748B] sm:inline">
                          {perm.code}
                        </span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
