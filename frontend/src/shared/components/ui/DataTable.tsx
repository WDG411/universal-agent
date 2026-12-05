// 系统统一数据表格组件：内置可选搜索、列排序、表头多选过滤、粘性表头、固定最大视口高度与分页栏。

import { useMemo, useState, type ReactNode } from 'react';
import {
  flexRender,
  getCoreRowModel,
  getPaginationRowModel,
  getSortedRowModel,
  useReactTable,
  type ColumnDef,
  type PaginationState,
  type SortingState,
} from '@tanstack/react-table';
import { ArrowDown, ArrowUp, ArrowUpDown, ChevronLeft, ChevronRight, Inbox, Search } from 'lucide-react';
import { cn } from '@/shared/lib/cn';
import { ColumnFilter, type TableColumnFilter } from './ColumnFilter';
import { Select } from './Select';

export interface DataTableColumnMeta {
  widthClass?: string;
}

export interface DataTableProps<T> {
  label: string;
  data: T[];
  columns: ColumnDef<T, unknown>[];
  getRowId: (row: T) => string;
  filters?: TableColumnFilter<T>[];
  defaultSortBy?: (a: T, b: T) => number;
  searchText?: (row: T) => string;
  searchPlaceholder?: string;
  action?: ReactNode;
  minTableWidthClass?: string;
  maxHeightClass?: string;
  defaultPageSize?: (typeof PAGE_SIZES)[number];
}

const PAGE_SIZES = [10, 20, 50, 100] as const;
// 稳定的空数组引用：避免未传 filters 时每次渲染生成新引用导致 filteredData 重算与分页死循环
const EMPTY_FILTERS: TableColumnFilter<never>[] = [];

function buildPageNumbers(current: number, totalPages: number): (number | 'ellipsis')[] {
  if (totalPages <= 7) {
    return Array.from({ length: totalPages }, (_, index) => index);
  }
  const pages: (number | 'ellipsis')[] = [0];
  const start = Math.max(1, current - 1);
  const end = Math.min(totalPages - 2, current + 1);
  if (start > 1) pages.push('ellipsis');
  for (let page = start; page <= end; page += 1) pages.push(page);
  if (end < totalPages - 2) pages.push('ellipsis');
  pages.push(totalPages - 1);
  return pages;
}

function matchesFilter<T>(row: T, filter: TableColumnFilter<T>, chosen: string[]): boolean {
  if (filter.valuesOf) {
    const values = filter.valuesOf(row);
    return chosen.some((target) => values.includes(target));
  }
  if (filter.valueOf) {
    return chosen.includes(filter.valueOf(row));
  }
  return true;
}

export function DataTable<T>({
  label,
  data,
  columns,
  getRowId,
  filters = EMPTY_FILTERS as TableColumnFilter<T>[],
  defaultSortBy,
  searchText,
  searchPlaceholder = `搜索${label}`,
  action,
  minTableWidthClass = 'min-w-[560px]',
  maxHeightClass = 'max-h-[calc(100dvh-13.5rem)]',
  defaultPageSize = 10,
}: DataTableProps<T>) {
  const [query, setQuery] = useState('');
  const [selectedFilters, setSelectedFilters] = useState<Record<string, string[]>>({});
  const [sorting, setSorting] = useState<SortingState>([]);
  const [pagination, setPagination] = useState<PaginationState>({
    pageIndex: 0,
    pageSize: defaultPageSize,
  });
  const needle = searchText ? query.trim().toLocaleLowerCase() : '';

  const filterMap = useMemo(
    () => new Map(filters.map((filter) => [filter.column, filter])),
    [filters],
  );

  const filteredData = useMemo(() => {
    const matches = data.filter((row) => {
      if (searchText && needle && !searchText(row).toLocaleLowerCase().includes(needle)) return false;
      for (const filter of filters) {
        const chosen = selectedFilters[filter.column];
        if (chosen?.length && !matchesFilter(row, filter, chosen)) return false;
      }
      return true;
    });
    return defaultSortBy ? [...matches].sort(defaultSortBy) : matches;
  }, [data, defaultSortBy, filters, needle, searchText, selectedFilters]);

  const hasActiveFilters = needle.length > 0 || Object.values(selectedFilters).some((values) => values.length > 0);
  const totalCount = filteredData.length;
  const pageCount = Math.max(1, Math.ceil(totalCount / pagination.pageSize));
  const currentPage = Math.min(pagination.pageIndex, pageCount - 1);

  const effectivePagination = useMemo<PaginationState>(
    () => (pagination.pageIndex === currentPage ? pagination : { ...pagination, pageIndex: currentPage }),
    [currentPage, pagination],
  );

  // 关闭 TanStack 内置 autoResetPageIndex，避免与受控分页状态形成渲染死循环；页码重置在搜索/筛选事件中显式完成
  const table = useReactTable({
    data: filteredData,
    columns,
    state: { sorting, pagination: effectivePagination },
    autoResetPageIndex: false,
    onSortingChange: setSorting,
    onPaginationChange: setPagination,
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
    getPaginationRowModel: getPaginationRowModel(),
    getRowId,
  });

  const rows = table.getRowModel().rows;
  const pageItems = buildPageNumbers(currentPage, pageCount);
  const showToolbar = Boolean(searchText || action);

  return (
    <div
      className={cn(
        'flex min-h-[340px] min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-[#E2E8F0] bg-white shadow-[0_1px_2px_rgba(15,23,42,0.03)] sm:min-h-[420px]',
        maxHeightClass,
      )}
    >
      {/* 固定顶部工具栏：仅在启用搜索或存在操作按钮时渲染 */}
      {showToolbar && (
        <div
          className={cn(
            'flex shrink-0 flex-wrap items-center gap-2 border-b border-[#E2E8F0] bg-white px-3 py-2.5 sm:px-4 sm:py-3',
            searchText ? 'justify-between' : 'justify-end',
          )}
        >
          {searchText && (
            <label className="relative flex min-w-0 flex-1 items-center sm:max-w-72">
              <Search aria-hidden="true" className="pointer-events-none absolute left-3 size-3.5 text-[#64748B]" />
              <input
                type="search"
                aria-label={searchPlaceholder}
                placeholder={searchPlaceholder}
                value={query}
                onChange={(event) => {
                  setQuery(event.target.value);
                  setPagination((prev) => (prev.pageIndex === 0 ? prev : { ...prev, pageIndex: 0 }));
                }}
                className="h-9 w-full rounded-full border border-[#E2E8F0] bg-[#F8FAFC] pr-3 pl-8.5 text-xs text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
              />
            </label>
          )}
          {action && <div className="shrink-0">{action}</div>}
        </div>
      )}

      {/* 中间独立滚动区：表头粘性固定，底部分页栏始终停留在视口内 */}
      <div className="relative min-h-0 flex-1 overflow-auto overscroll-x-contain">
        <table className={cn('w-full border-collapse text-center', minTableWidthClass)}>
          <colgroup>
            {table.getAllLeafColumns().map((column) => {
              const meta = column.columnDef.meta as DataTableColumnMeta | undefined;
              return <col key={column.id} className={meta?.widthClass} />;
            })}
          </colgroup>
          <thead className="sticky top-0 z-10 bg-[#F8FAFC] shadow-[inset_0_-1px_0_#E2E8F0]">
            {table.getHeaderGroups().map((headerGroup) => (
              <tr key={headerGroup.id}>
                {headerGroup.headers.map((header) => {
                  const canSort = header.column.getCanSort();
                  const sortState = header.column.getIsSorted();
                  const columnFilter = filterMap.get(header.column.id);
                  const selected = selectedFilters[header.column.id] ?? [];

                  return (
                    <th
                      key={header.id}
                      scope="col"
                      className="relative h-10 px-2.5 text-center text-xs font-semibold whitespace-nowrap text-[#475569] select-none not-last:after:absolute not-last:after:top-1/2 not-last:after:right-0 not-last:after:h-3.5 not-last:after:w-px not-last:after:-translate-y-1/2 not-last:after:bg-[#CBD5E1] not-last:after:content-[''] sm:h-11 sm:px-4"
                    >
                      <div className="inline-flex items-center justify-center gap-1">
                        {canSort ? (
                          <button
                            type="button"
                            onClick={header.column.getToggleSortingHandler()}
                            className="inline-flex cursor-pointer items-center gap-1 rounded px-1.5 py-1 text-xs font-semibold text-[#475569] transition-colors hover:bg-slate-200/60 hover:text-[#0F172A]"
                          >
                            {flexRender(header.column.columnDef.header, header.getContext())}
                            {sortState === 'asc' ? (
                              <ArrowUp aria-hidden="true" className="size-3.5 text-[#1D4ED8]" />
                            ) : sortState === 'desc' ? (
                              <ArrowDown aria-hidden="true" className="size-3.5 text-[#1D4ED8]" />
                            ) : (
                              <ArrowUpDown aria-hidden="true" className="size-3.5 text-[#94A3B8]" />
                            )}
                          </button>
                        ) : (
                          <span>{flexRender(header.column.columnDef.header, header.getContext())}</span>
                        )}
                        {columnFilter && columnFilter.options.length > 0 && (
                          <ColumnFilter
                            label={columnFilter.label}
                            options={columnFilter.options}
                            selected={selected}
                            onChange={(next) => {
                              setSelectedFilters((prev) => ({ ...prev, [columnFilter.column]: next }));
                              setPagination((prev) => (prev.pageIndex === 0 ? prev : { ...prev, pageIndex: 0 }));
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
            {rows.length > 0 ? (
              rows.map((row) => (
                <tr
                  key={row.id}
                  className="border-b border-[#F1F5F9] bg-white transition-colors hover:bg-[#F8FAFC]"
                >
                  {row.getVisibleCells().map((cell) => (
                    <td key={cell.id} className="px-2.5 py-2.5 text-center align-middle sm:px-4 sm:py-3">
                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                    </td>
                  ))}
                </tr>
              ))
            ) : (
              <tr>
                <td colSpan={columns.length} className="py-16 text-center align-middle sm:py-24">
                  <div className="flex flex-col items-center justify-center gap-2 text-[#94A3B8]">
                    <Inbox aria-hidden="true" className="size-8 stroke-[1.5]" />
                    <span className="text-xs font-medium">
                      {hasActiveFilters ? `没有匹配的${label}` : `暂无${label}`}
                    </span>
                  </div>
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      {/* 固定底部分页栏：移动端自动切换紧凑页码 */}
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-[#E2E8F0] bg-white px-3 py-2 text-xs text-[#64748B] sm:px-4 sm:py-2.5">
        <span>共 {totalCount} 条</span>

        {totalCount > 0 && (
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              aria-label="上一页"
              disabled={!table.getCanPreviousPage()}
              onClick={() => table.previousPage()}
              className="inline-flex size-7 cursor-pointer items-center justify-center rounded-md border border-[#E2E8F0] bg-white text-[#475569] transition-colors hover:border-[#CBD5E1] hover:bg-[#F8FAFC] disabled:cursor-not-allowed disabled:opacity-40"
            >
              <ChevronLeft aria-hidden="true" className="size-3.5" />
            </button>

            <span className="px-1.5 font-mono text-xs text-[#334155] sm:hidden">
              {currentPage + 1} / {pageCount}
            </span>

            {pageItems.map((item, index) => (
              item === 'ellipsis' ? (
                <span key={`ellipsis-${index}`} className="hidden px-1 text-[#94A3B8] sm:inline">…</span>
              ) : (
                <button
                  key={item}
                  type="button"
                  onClick={() => table.setPageIndex(item)}
                  aria-current={item === currentPage ? 'page' : undefined}
                  className={cn(
                    'hidden h-7 min-w-7 cursor-pointer items-center justify-center rounded-md border px-2 text-xs transition-colors sm:inline-flex',
                    item === currentPage
                      ? 'border-[#1D4ED8] bg-[#EFF6FF] font-semibold text-[#1D4ED8]'
                      : 'border-[#E2E8F0] bg-white text-[#475569] hover:border-[#CBD5E1] hover:bg-[#F8FAFC]',
                  )}
                >
                  {item + 1}
                </button>
              )
            ))}

            <button
              type="button"
              aria-label="下一页"
              disabled={!table.getCanNextPage()}
              onClick={() => table.nextPage()}
              className="inline-flex size-7 cursor-pointer items-center justify-center rounded-md border border-[#E2E8F0] bg-white text-[#475569] transition-colors hover:border-[#CBD5E1] hover:bg-[#F8FAFC] disabled:cursor-not-allowed disabled:opacity-40"
            >
              <ChevronRight aria-hidden="true" className="size-3.5" />
            </button>

            <Select
              ariaLabel="每页显示条数"
              value={String(pagination.pageSize)}
              onValueChange={(value) => setPagination({ pageIndex: 0, pageSize: Number(value) })}
              options={PAGE_SIZES.map((size) => ({ value: String(size), label: `${size} 条/页` }))}
              className="ml-0.5 h-7 w-22 rounded-md px-2 text-xs font-normal text-[#475569] sm:ml-1 sm:w-24"
            />
          </div>
        )}
      </div>
    </div>
  );
}
