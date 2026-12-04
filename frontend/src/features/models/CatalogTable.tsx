import { useMemo, useRef, useState, type ReactNode } from 'react';
import {
  flexRender, getCoreRowModel, getPaginationRowModel, useReactTable,
  type ColumnDef, type Table,
} from '@tanstack/react-table';
import { ChevronLeft, ChevronRight, Rows2, Rows3, Search } from 'lucide-react';
import { Button } from '@/shared/components/ui/Button';
import { Select } from '@/shared/components/ui/Select';
import { cn } from '@/shared/lib/cn';
import { CatalogColumnFilter, type CatalogFilter } from './CatalogColumnFilter';

type TableDensity = 'compact' | 'comfortable';

interface CatalogTableProps<T extends { id: string }> {
  label: string;
  data: T[];
  columns: ColumnDef<T>[];
  filters: CatalogFilter<T>[];
  nameOf: (row: T) => string;
  searchText: (row: T) => string;
  searchPlaceholder: string;
  action?: ReactNode;
}

const byName = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });
const pageSizes = [10, 20, 50, 100].map((size) => ({ value: String(size), label: `${size} 条/页` }));
const noSelection: string[] = [];

function CatalogPagination<T>({ table, resetScroll }: { table: Table<T>; resetScroll: () => void }) {
  const { pageIndex, pageSize } = table.getState().pagination;
  const current = pageIndex + 1;
  const last = table.getPageCount();
  const total = table.getRowCount();
  const windowStart = Math.max(2, Math.min(current - 1, last - 3));
  const pages = last <= 7
    ? Array.from({ length: last }, (_, i) => i + 1)
    : [1, windowStart, windowStart + 1, windowStart + 2, last];

  function go(page: number) {
    table.setPageIndex(page - 1);
    resetScroll();
  }

  return (
    <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-[#E2E8F0] bg-white px-3 py-2 sm:px-4">
      <span className="font-mono text-xs tabular-nums whitespace-nowrap text-[#475569]" aria-live="polite">
        {`共 ${total} 条`}
      </span>
      <nav aria-label="列表分页" className="ml-auto flex items-center gap-1">
        <Button variant="outline" size="icon" className="size-7 rounded-lg sm:size-8" aria-label="上一页" disabled={!table.getCanPreviousPage()} onClick={() => go(current - 1)}>
          <ChevronLeft aria-hidden="true" className="size-4" />
        </Button>
        <div className="hidden items-center gap-1 md:flex">
          {pages.map((page, index) => (
            <span key={page} className="inline-flex items-center gap-1">
              {index > 0 && page - pages[index - 1] > 1 && <span aria-hidden="true" className="px-1 text-xs text-[#64748B]">…</span>}
              <Button
                variant="ghost"
                size="icon"
                className={cn(
                  'size-7 rounded-lg font-mono text-xs tabular-nums transition-none sm:size-8',
                  page === current && 'border border-[#1D4ED8] bg-[#DBEAFE] text-[#1D4ED8] hover:bg-[#DBEAFE] hover:text-[#1D4ED8]',
                )}
                aria-label={`第 ${page} 页`}
                aria-current={page === current ? 'page' : undefined}
                onClick={() => go(page)}
              >
                {page}
              </Button>
            </span>
          ))}
        </div>
        {last > 0 && <span className="px-0.5 font-mono text-xs tabular-nums whitespace-nowrap text-[#475569] md:hidden">{current} / {last} 页</span>}
        <Button variant="outline" size="icon" className="size-7 rounded-lg sm:size-8" aria-label="下一页" disabled={!table.getCanNextPage()} onClick={() => go(current + 1)}>
          <ChevronRight aria-hidden="true" className="size-4" />
        </Button>
        <Select
          ariaLabel="每页条数"
          className="h-7 w-23 gap-1 px-2 sm:ml-1 sm:h-8 sm:w-25 sm:px-3"
          options={pageSizes}
          value={String(pageSize)}
          onValueChange={(value) => {
            table.setPagination({ pageIndex: 0, pageSize: Number(value) });
            resetScroll();
          }}
        />
      </nav>
    </div>
  );
}

export function CatalogTable<T extends { id: string }>({
  label, data, columns, filters, nameOf, searchText, searchPlaceholder, action,
}: CatalogTableProps<T>) {
  const [query, setQuery] = useState('');
  const [density, setDensity] = useState<TableDensity>('compact');
  const [pagination, setPagination] = useState({ pageIndex: 0, pageSize: 20 });
  const [selected, setSelected] = useState<Record<string, string[]>>({});
  const viewport = useRef<HTMLDivElement>(null);
  const filterByColumn = new Map(filters.map((filter) => [filter.column, filter]));
  const needle = query.trim().toLocaleLowerCase();
  const ordered = useMemo(() => {
    const active = filters.filter(({ column }) => selected[column]?.length);
    const matches = data.filter((row) => (
      (!needle || searchText(row).toLocaleLowerCase().includes(needle))
      && active.every(({ column, valueOf }) => selected[column].includes(valueOf(row)))
    ));
    return matches.sort((a, b) => byName.compare(nameOf(a), nameOf(b)));
  }, [data, filters, nameOf, needle, searchText, selected]);
  const pageIndex = Math.min(pagination.pageIndex, Math.max(0, Math.ceil(ordered.length / pagination.pageSize) - 1));
  if (pageIndex !== pagination.pageIndex) setPagination({ ...pagination, pageIndex });

  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: ordered,
    columns,
    getRowId: (row) => row.id,
    state: { pagination },
    onPaginationChange: setPagination,
    autoResetPageIndex: false,
    getCoreRowModel: getCoreRowModel(),
    getPaginationRowModel: getPaginationRowModel(),
  });

  function resetScroll() {
    if (viewport.current) viewport.current.scrollTop = 0;
  }

  function resetPage() {
    table.setPageIndex(0);
    resetScroll();
  }

  const pageRows = table.getRowModel().rows;
  const hasFilters = !!needle || filters.some(({ column }) => selected[column]?.length);
  const compact = density === 'compact';

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[#E2E8F0] px-3 py-2.5 sm:px-4">
        <label className="relative flex min-w-44 max-w-72 flex-1 items-center">
          <Search aria-hidden="true" className="pointer-events-none absolute left-3 size-3.5 text-[#64748B]" />
          <input
            type="search"
            aria-label={`搜索${label}`}
            placeholder={searchPlaceholder}
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              resetPage();
            }}
            className="h-8 w-full rounded-full border border-[#E2E8F0] bg-[#F8FAFC] pr-3 pl-8.5 text-xs text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
          />
        </label>

        <div className="flex items-center gap-2">
          <div
            role="group"
            aria-label="表格密度"
            className="inline-flex items-center rounded-full bg-[#F1F5F9] p-0.5 text-[11px] font-medium"
          >
            <button
              type="button"
              aria-pressed={compact}
              onClick={() => setDensity('compact')}
              title="紧凑行高"
              className={cn(
                'inline-flex cursor-pointer items-center gap-1 rounded-full px-2.5 py-1 transition-colors',
                compact ? 'bg-white text-[#1D4ED8] shadow-xs' : 'text-[#475569] hover:text-[#0F172A]',
              )}
            >
              <Rows3 className="size-3" />
              <span>紧凑</span>
            </button>
            <button
              type="button"
              aria-pressed={!compact}
              onClick={() => setDensity('comfortable')}
              title="标准行高"
              className={cn(
                'inline-flex cursor-pointer items-center gap-1 rounded-full px-2.5 py-1 transition-colors',
                !compact ? 'bg-white text-[#1D4ED8] shadow-xs' : 'text-[#475569] hover:text-[#0F172A]',
              )}
            >
              <Rows2 className="size-3" />
              <span>标准</span>
            </button>
          </div>
          {action}
        </div>
      </div>

      <div
        ref={viewport}
        role="region"
        aria-label={`${label}数据区`}
        tabIndex={0}
        className="min-h-0 flex-1 overflow-auto overscroll-contain focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[#1D4ED8] [scrollbar-gutter:stable]"
      >
        <table
          aria-label={`${label}列表`}
          className={cn(
            'w-full min-w-[34rem] border-separate border-spacing-0 text-left',
            compact ? 'text-xs' : 'text-[13px]',
          )}
        >
          <thead className="sticky top-0 z-10 bg-[#F1F5F9]/85 text-[11px] text-[#475569] backdrop-blur-xs">
            {table.getHeaderGroups().map((headerGroup) => (
              <tr key={headerGroup.id}>
                {headerGroup.headers.map((header) => {
                  const filter = filterByColumn.get(header.column.id);
                  return (
                    <th
                      key={header.id}
                      scope="col"
                      className={cn(
                        'border-b border-[#E2E8F0] px-4 font-medium whitespace-nowrap',
                        compact ? 'h-8' : 'h-10',
                        header.id === 'actions' && 'w-px text-right',
                      )}
                    >
                      <div className={cn('flex items-center gap-1.5', header.id === 'actions' && 'justify-end')}>
                        {flexRender(header.column.columnDef.header, header.getContext())}
                        {filter && (
                          <CatalogColumnFilter
                            label={filter.label}
                            options={filter.options}
                            selected={selected[filter.column] ?? noSelection}
                            onChange={(values) => {
                              setSelected((state) => ({ ...state, [filter.column]: values }));
                              resetPage();
                            }}
                          />
                        )}
                      </div>
                    </th>
                  );
                })}
              </tr>
            ))}
          </thead>
          <tbody>
            {pageRows.map((row) => (
              <tr key={row.id} className="transition-colors hover:bg-[#F8FAFC]">
                {row.getVisibleCells().map((cell) => (
                  <td
                    key={cell.id}
                    className={cn(
                      'border-t border-[#E2E8F0]/75 px-4',
                      compact ? 'py-1.5' : 'py-2.5',
                      cell.column.id === 'actions' && 'text-right whitespace-nowrap',
                    )}
                  >
                    {flexRender(cell.column.columnDef.cell, cell.getContext())}
                  </td>
                ))}
              </tr>
            ))}
            {!pageRows.length && (
              <tr>
                <td colSpan={table.getVisibleLeafColumns().length} className="px-4 py-9 text-center text-xs text-[#64748B]">
                  {hasFilters ? `没有匹配的${label}` : `暂无${label}`}
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
      <CatalogPagination table={table} resetScroll={resetScroll} />
    </div>
  );
}
