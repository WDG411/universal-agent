// 系统统一数据表格组件：支持左右拖拽调整列宽（双击重置）、粘性表头、网格分割线与紧凑自然空态。

import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from 'react';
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
import { ArrowDown, ArrowUp, ArrowUpDown, ChevronLeft, ChevronRight, Inbox, RotateCcw, Search } from 'lucide-react';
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
const EMPTY_FILTERS: TableColumnFilter<never>[] = [];
const MIN_COLUMN_WIDTH = 72;
const MAX_COLUMN_WIDTH = 1200;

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
  const [columnWidths, setColumnWidths] = useState<Record<string, number> | null>(null);
  const [resizingColumnId, setResizingColumnId] = useState<string | null>(null);
  const tableRef = useRef<HTMLTableElement | null>(null);
  const cleanupResizeRef = useRef<(() => void) | null>(null);
  const needle = searchText ? query.trim().toLocaleLowerCase() : '';

  useEffect(() => {
    return () => {
      cleanupResizeRef.current?.();
    };
  }, []);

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

  // TanStack Table v8 returns unstable object methods by design; opt out of React Compiler memoization check.
  // eslint-disable-next-line react-hooks/incompatible-library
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

  const leafColumns = table.getAllLeafColumns();
  const isResized = columnWidths !== null && leafColumns.every((column) => typeof columnWidths[column.id] === 'number');
  const totalResizedWidth = isResized
    ? leafColumns.reduce((sum, column) => sum + (columnWidths[column.id] ?? 120), 0)
    : undefined;

  const handleResetFilters = useCallback(() => {
    setQuery('');
    setSelectedFilters({});
    setPagination((prev) => (prev.pageIndex === 0 ? prev : { ...prev, pageIndex: 0 }));
  }, []);

  const handleResetColumnWidths = useCallback(() => {
    setColumnWidths(null);
  }, []);

  const handleResizeStart = useCallback(
    (columnId: string, event: ReactPointerEvent<HTMLDivElement>) => {
      event.preventDefault();
      event.stopPropagation();

      const tableEl = tableRef.current;
      if (!tableEl) return;

      const measured: Record<string, number> = {};
      if (columnWidths && leafColumns.every((col) => typeof columnWidths[col.id] === 'number')) {
        for (const col of leafColumns) {
          measured[col.id] = columnWidths[col.id] ?? 140;
        }
      } else {
        const headerCells = tableEl.querySelectorAll<HTMLTableCellElement>('thead tr:first-child th');
        leafColumns.forEach((col, index) => {
          const rectWidth = headerCells[index]?.getBoundingClientRect().width ?? 140;
          measured[col.id] = Math.max(MIN_COLUMN_WIDTH, Math.round(rectWidth));
        });
      }

      const startX = event.clientX;
      const startWidth = measured[columnId] ?? 140;
      setColumnWidths(measured);
      setResizingColumnId(columnId);

      const previousCursor = document.body.style.cursor;
      const previousUserSelect = document.body.style.userSelect;
      document.body.style.cursor = 'col-resize';
      document.body.style.userSelect = 'none';

      const handlePointerMove = (moveEvent: PointerEvent) => {
        const delta = moveEvent.clientX - startX;
        const nextWidth = Math.min(MAX_COLUMN_WIDTH, Math.max(MIN_COLUMN_WIDTH, Math.round(startWidth + delta)));
        setColumnWidths((prev) => ({
          ...(prev ?? measured),
          [columnId]: nextWidth,
        }));
      };

      const stopResize = () => {
        window.removeEventListener('pointermove', handlePointerMove);
        window.removeEventListener('pointerup', stopResize);
        window.removeEventListener('pointercancel', stopResize);
        document.body.style.cursor = previousCursor;
        document.body.style.userSelect = previousUserSelect;
        setResizingColumnId(null);
        cleanupResizeRef.current = null;
      };

      cleanupResizeRef.current?.();
      cleanupResizeRef.current = stopResize;

      window.addEventListener('pointermove', handlePointerMove);
      window.addEventListener('pointerup', stopResize);
      window.addEventListener('pointercancel', stopResize);
    },
    [columnWidths, leafColumns],
  );

  const rows = table.getRowModel().rows;
  const pageItems = buildPageNumbers(currentPage, pageCount);
  const showToolbar = Boolean(searchText || action || isResized);

  return (
    <div
      className={cn(
        'flex min-w-0 flex-col overflow-hidden rounded-2xl border border-outline-variant bg-surface-container-lowest shadow-subtle dark:bg-surface-container-low',
        maxHeightClass,
      )}
    >
      {showToolbar && (
        <div
          className={cn(
            'flex shrink-0 flex-wrap items-center gap-2 border-b border-outline-variant bg-surface-container-lowest px-3 py-2.5 sm:px-4 sm:py-3 dark:bg-surface-container-low',
            searchText ? 'justify-between' : 'justify-end',
          )}
        >
          {searchText && (
            <label className="relative flex min-w-0 flex-1 items-center sm:max-w-72">
              <Search aria-hidden="true" className="pointer-events-none absolute left-3 size-3.5 text-on-surface-variant" />
              <input
                type="search"
                aria-label={searchPlaceholder}
                placeholder={searchPlaceholder}
                value={query}
                onChange={(event) => {
                  setQuery(event.target.value);
                  setPagination((prev) => (prev.pageIndex === 0 ? prev : { ...prev, pageIndex: 0 }));
                }}
                className="h-9 w-full rounded-full border border-outline-variant bg-surface-container-low pr-3 pl-8.5 text-xs text-on-surface placeholder:text-on-surface-variant/70 transition-colors focus:border-primary focus:bg-surface-container-lowest focus:outline-none focus:ring-2 focus:ring-primary/20 dark:bg-surface-container dark:focus:bg-surface-container-high"
              />
            </label>
          )}
          <div className="flex shrink-0 items-center gap-2">
            {isResized && (
              <button
                type="button"
                onClick={handleResetColumnWidths}
                title="恢复默认列宽"
                className="inline-flex h-8 cursor-pointer items-center gap-1 rounded-full border border-outline-variant bg-surface-container-low px-2.5 text-xs font-medium text-on-surface-variant transition-colors hover:border-outline hover:bg-surface-container hover:text-on-surface"
              >
                <RotateCcw aria-hidden="true" className="size-3" />
                <span>重置列宽</span>
              </button>
            )}
            {action}
          </div>
        </div>
      )}

      <div className="relative min-h-0 flex-1 overflow-auto overscroll-x-contain">
        <table
          ref={tableRef}
          style={isResized && totalResizedWidth ? { width: `${totalResizedWidth}px`, minWidth: '100%' } : undefined}
          className={cn(
            'table-fixed border-separate border-spacing-0 text-center',
            !isResized && cn('w-full', minTableWidthClass),
          )}
        >
          <colgroup>
            {leafColumns.map((column) => {
              const meta = column.columnDef.meta as DataTableColumnMeta | undefined;
              const customWidth = isResized ? columnWidths[column.id] : undefined;
              return (
                <col
                  key={column.id}
                  className={isResized ? undefined : meta?.widthClass}
                  style={customWidth ? { width: `${customWidth}px` } : undefined}
                />
              );
            })}
          </colgroup>
          <thead className="sticky top-0 z-10 bg-surface-container-low dark:bg-surface-container">
            {table.getHeaderGroups().map((headerGroup) => (
              <tr key={headerGroup.id}>
                {headerGroup.headers.map((header) => {
                  const canSort = header.column.getCanSort();
                  const sortState = header.column.getIsSorted();
                  const columnFilter = filterMap.get(header.column.id);
                  const selected = selectedFilters[header.column.id] ?? [];
                  const isResizing = resizingColumnId === header.column.id;

                  return (
                    <th
                      key={header.id}
                      scope="col"
                      className="group/th relative h-10 overflow-hidden border-r border-b border-outline-variant px-2.5 text-center text-xs font-semibold whitespace-nowrap text-on-surface-variant select-none last:border-r-0 sm:h-11 sm:px-4"
                    >
                      <div className="inline-flex max-w-full items-center justify-center gap-1 overflow-hidden">
                        {canSort ? (
                          <button
                            type="button"
                            onClick={header.column.getToggleSortingHandler()}
                            className="inline-flex min-w-0 cursor-pointer items-center gap-1 rounded px-1.5 py-1 text-xs font-semibold text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface"
                          >
                            <span className="truncate">{flexRender(header.column.columnDef.header, header.getContext())}</span>
                            {sortState === 'asc' ? (
                              <ArrowUp aria-hidden="true" className="size-3.5 shrink-0 text-primary" />
                            ) : sortState === 'desc' ? (
                              <ArrowDown aria-hidden="true" className="size-3.5 shrink-0 text-primary" />
                            ) : (
                              <ArrowUpDown aria-hidden="true" className="size-3.5 shrink-0 text-on-surface-variant/60" />
                            )}
                          </button>
                        ) : (
                          <span className="truncate">{flexRender(header.column.columnDef.header, header.getContext())}</span>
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

                      <div
                        role="separator"
                        aria-orientation="vertical"
                        aria-label="左右拖动调整列宽，双击恢复默认宽度"
                        title="左右拖动调整列宽（双击重置）"
                        onPointerDown={(event) => handleResizeStart(header.column.id, event)}
                        onDoubleClick={(event) => {
                          event.preventDefault();
                          event.stopPropagation();
                          handleResetColumnWidths();
                        }}
                        className="group/resizer absolute top-0 right-0 z-20 flex h-full w-2.5 cursor-col-resize touch-none items-center justify-end select-none"
                      >
                        <span
                          aria-hidden="true"
                          className={cn(
                            'h-full w-0.5 transition-colors duration-150',
                            isResizing
                              ? 'bg-primary'
                              : 'bg-transparent group-hover/resizer:bg-primary/70',
                          )}
                        />
                      </div>
                    </th>
                  );
                })}
              </tr>
            ))}
          </thead>

          <tbody>
            {rows.length > 0 ? (
              rows.map((row, rowIndex) => {
                const isLastRow = rowIndex === rows.length - 1;
                return (
                  <tr
                    key={row.id}
                    className="bg-surface-container-lowest transition-colors hover:bg-surface-container-low/80 dark:bg-surface-container-low dark:hover:bg-surface-container/80"
                  >
                    {row.getVisibleCells().map((cell) => (
                      <td
                        key={cell.id}
                        className={cn(
                          'overflow-hidden border-r border-outline-variant/80 px-2.5 py-2.5 text-center align-middle text-on-surface last:border-r-0 sm:px-4 sm:py-3',
                          !isLastRow && 'border-b',
                        )}
                      >
                        {flexRender(cell.column.columnDef.cell, cell.getContext())}
                      </td>
                    ))}
                  </tr>
                );
              })
            ) : (
              <tr>
                <td
                  colSpan={columns.length}
                  className="bg-surface-container-low/45 px-6 py-12 text-center align-middle sm:py-16 dark:bg-surface-container/35"
                >
                  <div className="mx-auto flex max-w-xs flex-col items-center justify-center gap-2.5">
                    <span className="inline-flex size-11 items-center justify-center rounded-full border border-outline-variant/70 bg-surface-container text-on-surface-variant/75">
                      <Inbox aria-hidden="true" className="size-5 stroke-[1.6]" />
                    </span>
                    <div className="space-y-1">
                      <p className="text-[13px] font-medium text-on-surface">
                        {hasActiveFilters ? `没有匹配的${label}` : `暂无${label}`}
                      </p>
                      <p className="text-xs text-on-surface-variant">
                        {hasActiveFilters ? '可尝试调整搜索词或清除当前筛选条件' : '新增或同步数据后将在此展示'}
                      </p>
                    </div>
                    {hasActiveFilters && (
                      <button
                        type="button"
                        onClick={handleResetFilters}
                        className="mt-1 inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-outline-variant bg-surface-container-lowest px-3 py-1 text-xs font-medium text-primary transition-colors hover:border-primary hover:bg-secondary-container dark:bg-surface-container"
                      >
                        <RotateCcw aria-hidden="true" className="size-3" />
                        <span>清空筛选条件</span>
                      </button>
                    )}
                  </div>
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>

      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-outline-variant bg-surface-container-lowest px-3 py-2 text-xs text-on-surface-variant sm:px-4 sm:py-2.5 dark:bg-surface-container-low">
        <span className="tabular-nums">共 {totalCount} 条</span>

        {totalCount > 0 && (
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              aria-label="上一页"
              disabled={!table.getCanPreviousPage()}
              onClick={() => table.previousPage()}
              className="inline-flex size-7 cursor-pointer items-center justify-center rounded-md border border-outline-variant bg-surface-container-lowest text-on-surface-variant transition-colors hover:border-outline hover:bg-surface-container-low disabled:cursor-not-allowed disabled:opacity-40 dark:bg-surface-container"
            >
              <ChevronLeft aria-hidden="true" className="size-3.5" />
            </button>

            <span className="px-1.5 font-mono text-xs tabular-nums text-on-surface sm:hidden">
              {currentPage + 1} / {pageCount}
            </span>

            {pageItems.map((item, index) => (
              item === 'ellipsis' ? (
                <span key={`ellipsis-${index}`} className="hidden px-1 text-on-surface-variant/60 sm:inline">…</span>
              ) : (
                <button
                  key={item}
                  type="button"
                  onClick={() => table.setPageIndex(item)}
                  aria-current={item === currentPage ? 'page' : undefined}
                  className={cn(
                    'hidden h-7 min-w-7 cursor-pointer items-center justify-center rounded-md border px-2 font-mono text-xs tabular-nums transition-colors sm:inline-flex',
                    item === currentPage
                      ? 'border-primary bg-primary/12 font-semibold text-primary'
                      : 'border-outline-variant bg-surface-container-lowest text-on-surface-variant hover:border-outline hover:bg-surface-container-low dark:bg-surface-container',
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
              className="inline-flex size-7 cursor-pointer items-center justify-center rounded-md border border-outline-variant bg-surface-container-lowest text-on-surface-variant transition-colors hover:border-outline hover:bg-surface-container-low disabled:cursor-not-allowed disabled:opacity-40 dark:bg-surface-container"
            >
              <ChevronRight aria-hidden="true" className="size-3.5" />
            </button>

            <Select
              ariaLabel="每页条数"
              value={String(pagination.pageSize)}
              onValueChange={(value) => setPagination({ pageIndex: 0, pageSize: Number(value) })}
              options={PAGE_SIZES.map((size) => ({ value: String(size), label: `${size} 条/页` }))}
              className="ml-0.5 h-7 w-22 rounded-md px-2 text-xs font-normal text-on-surface-variant sm:ml-1 sm:w-24"
            />
          </div>
        )}
      </div>
    </div>
  );
}
