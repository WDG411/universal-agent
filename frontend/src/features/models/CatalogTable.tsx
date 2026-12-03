import { useMemo, useRef, useState, type ReactNode } from 'react';
import {
  flexRender, getCoreRowModel, getPaginationRowModel, useReactTable,
  type ColumnDef, type Table,
} from '@tanstack/react-table';
import { ChevronLeft, ChevronRight, Search } from 'lucide-react';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { Select } from '@/shared/components/ui/Select';
import { cn } from '@/shared/lib/cn';
import { CatalogColumnFilter, type CatalogFilter } from './CatalogColumnFilter';

interface RowGroup {
  id: string;
  label: string;
}

export interface CatalogGrouping<T> {
  column: string;
  label: string;
  group: (row: T) => RowGroup;
}

interface CatalogTableProps<T extends { id: string }> {
  label: string;
  data: T[];
  columns: ColumnDef<T>[];
  groupings: CatalogGrouping<T>[];
  filters: CatalogFilter<T>[];
  nameOf: (row: T) => string;
  searchText: (row: T) => string;
  searchPlaceholder: string;
  action?: ReactNode;
}

const byName = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });
const ungrouped = { id: '', label: '' };
const pageSizes = [10, 20, 50, 100].map((size) => ({ value: String(size), label: `${size} 条/页` }));
const noSelection: string[] = [];

function groupRows<T>(rows: T[], group?: (row: T) => RowGroup) {
  const sections = new Map<string, { label: string; rows: T[] }>();
  for (const row of rows) {
    const { id, label } = group?.(row) ?? ungrouped;
    const section = sections.get(id);
    if (section) section.rows.push(row);
    else sections.set(id, { label, rows: [row] });
  }
  return sections;
}

function CatalogPagination<T>({ table, resetScroll }: { table: Table<T>; resetScroll: () => void }) {
  const { pageIndex, pageSize } = table.getState().pagination;
  const current = pageIndex + 1;
  const last = table.getPageCount();
  const total = table.getRowCount();
  const firstRow = pageIndex * pageSize + 1;
  const lastRow = Math.min(firstRow + pageSize - 1, total);
  const windowStart = Math.max(2, Math.min(current - 1, last - 3));
  const pages = last <= 7
    ? Array.from({ length: last }, (_, i) => i + 1)
    : [1, windowStart, windowStart + 1, windowStart + 2, last];

  function go(page: number) {
    table.setPageIndex(page - 1);
    resetScroll();
  }

  return (
    <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-slate-200 bg-white px-2.5 py-2 sm:px-4">
      <span className="text-xs tabular-nums whitespace-nowrap text-slate-600" aria-live="polite">
        {total ? `${firstRow}–${lastRow} / 共 ${total} 条` : '共 0 条'}
      </span>
      <nav aria-label="列表分页" className="ml-auto flex items-center gap-1">
        <Button variant="outline" size="icon" className="size-7 sm:size-8" aria-label="上一页" disabled={!table.getCanPreviousPage()} onClick={() => go(current - 1)}>
          <ChevronLeft aria-hidden="true" className="size-4" />
        </Button>
        <div className="hidden items-center gap-1 md:flex">
          {pages.map((page, index) => (
            <span key={page} className="inline-flex items-center gap-1">
              {index > 0 && page - pages[index - 1] > 1 && <span aria-hidden="true" className="px-1 text-xs text-slate-400">…</span>}
              <Button
                variant="ghost"
                size="icon"
                className={cn(
                  'text-xs tabular-nums transition-none',
                  page === current && 'border border-blue-500 bg-blue-50 text-blue-700 hover:bg-blue-50 hover:text-blue-700',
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
        {last > 0 && <span className="px-0.5 text-xs tabular-nums whitespace-nowrap text-slate-600 md:hidden">{current} / {last} 页</span>}
        <Button variant="outline" size="icon" className="size-7 sm:size-8" aria-label="下一页" disabled={!table.getCanNextPage()} onClick={() => go(current + 1)}>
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
  label, data, columns, groupings, filters, nameOf, searchText, searchPlaceholder, action,
}: CatalogTableProps<T>) {
  const [query, setQuery] = useState('');
  const [groupBy, setGroupBy] = useState(groupings[0]?.column ?? 'none');
  const [pagination, setPagination] = useState({ pageIndex: 0, pageSize: 10 });
  const [selected, setSelected] = useState<Record<string, string[]>>({});
  const viewport = useRef<HTMLDivElement>(null);
  const grouping = groupings.find(({ column }) => column === groupBy);
  const filterByColumn = new Map(filters.map((filter) => [filter.column, filter]));
  const needle = query.trim().toLocaleLowerCase();
  const ordered = useMemo(() => {
    const active = filters.filter(({ column }) => selected[column]?.length);
    const matches = data.filter((row) => (
      (!needle || searchText(row).toLocaleLowerCase().includes(needle))
      && active.every(({ column, valueOf }) => selected[column].includes(valueOf(row)))
    ));
    matches.sort((a, b) => byName.compare(nameOf(a), nameOf(b)));
    // Order whole groups before paginating records so each group stays contiguous across pages.
    const sections = groupRows(matches, grouping?.group);
    return Array.from(sections.values()).sort((a, b) => byName.compare(a.label, b.label)).flatMap(({ rows }) => rows);
  }, [data, filters, grouping, nameOf, needle, searchText, selected]);
  const pageIndex = Math.min(pagination.pageIndex, Math.max(0, Math.ceil(ordered.length / pagination.pageSize) - 1));
  if (pageIndex !== pagination.pageIndex) setPagination({ ...pagination, pageIndex });

  // TanStack Table manages pagination and row metadata. Its table instance is intentionally mutable.
  // eslint-disable-next-line react-hooks/incompatible-library
  const table = useReactTable({
    data: ordered,
    columns,
    getRowId: (row) => row.id,
    state: {
      pagination,
      columnVisibility: grouping && !filterByColumn.has(grouping.column) ? { [grouping.column]: false } : {},
    },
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
  // Repeat the group heading when a page starts part-way through that group.
  const sections = groupRows(pageRows, grouping && ((row) => grouping.group(row.original)));
  const hasFilters = !!needle || filters.some(({ column }) => selected[column]?.length);

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]">
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-slate-200/80 px-3 py-2.5 sm:px-4">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
          <div className="relative min-w-40 flex-1 sm:max-w-72">
            <Search aria-hidden="true" className="pointer-events-none absolute top-2 left-3 size-4 text-slate-400" />
            <Input
              className="h-8 pl-9"
              aria-label={`搜索${label}`}
              placeholder={searchPlaceholder}
              value={query}
              onChange={(event) => {
                setQuery(event.target.value);
                resetPage();
              }}
            />
          </div>
          <Select
            ariaLabel={`${label}分组方式`}
            className="h-8 w-auto min-w-28 gap-2"
            value={groupBy}
            options={[...groupings.map(({ column, label }) => ({ value: column, label })), { value: 'none', label: '不分组' }]}
            onValueChange={(value) => {
              setGroupBy(value);
              resetPage();
            }}
          />
        </div>
        {action}
      </div>
      <div
        ref={viewport}
        role="region"
        aria-label={`${label}数据区`}
        tabIndex={0}
        className="min-h-0 flex-1 overflow-auto overscroll-contain focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-blue-400 [scrollbar-gutter:stable]"
      >
        <table aria-label={`${label}列表`} className="w-full min-w-[34rem] border-separate border-spacing-0 text-left text-sm">
          <thead className="sticky top-0 z-10 bg-slate-50 text-xs text-slate-600">
            {table.getHeaderGroups().map((headerGroup) => (
              <tr key={headerGroup.id}>
                {headerGroup.headers.map((header) => {
                  const filter = filterByColumn.get(header.column.id);
                  return (
                    <th
                      key={header.id}
                      scope="col"
                      className={cn(
                        'h-10 border-b border-slate-200/80 px-4 font-medium whitespace-nowrap',
                        header.id === 'actions' && 'w-px text-right',
                      )}
                    >
                      <div className={cn('flex items-center gap-2', header.id === 'actions' && 'justify-end')}>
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
          {Array.from(sections, ([id, section]) => (
            <tbody key={id}>
              {grouping && (
                <tr>
                  <th scope="rowgroup" colSpan={table.getVisibleLeafColumns().length} className="bg-slate-50/70 px-4 py-2 text-xs font-semibold text-slate-700">
                    {section.label}
                  </th>
                </tr>
              )}
              {section.rows.map((row) => (
                <tr key={row.id} className="transition-colors hover:bg-slate-50/60">
                  {row.getVisibleCells().map((cell) => (
                    <td
                      key={cell.id}
                      className={cn('border-t border-slate-100 px-4 py-2.5', cell.column.id === 'actions' && 'text-right whitespace-nowrap')}
                    >
                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          ))}
          {!pageRows.length && (
            <tbody>
              <tr>
                <td colSpan={table.getVisibleLeafColumns().length} className="px-4 py-9 text-center text-sm text-slate-500">
                  {hasFilters ? `没有匹配的${label}` : `暂无${label}`}
                </td>
              </tr>
            </tbody>
          )}
        </table>
      </div>
      <CatalogPagination table={table} resetScroll={resetScroll} />
    </div>
  );
}
