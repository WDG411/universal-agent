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
  nameOf: (row: T) => string;
  searchText: (row: T) => string;
  searchPlaceholder: string;
  action?: ReactNode;
}

const byName = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });
const ungrouped = { id: '', label: '' };
const pageSizes = [10, 20, 50, 100].map((size) => ({ value: String(size), label: `${size} 条/页` }));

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
  const pages = Array.from({ length: last }, (_, i) => i + 1).filter(
    (page) => last <= 5 || page === 1 || page === last || Math.abs(page - current) <= 1,
  );

  function go(page: number) {
    table.setPageIndex(page - 1);
    resetScroll();
  }

  return (
    <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-t border-slate-200/80 px-4 py-2.5">
      <span className="text-xs tabular-nums text-slate-500" aria-live="polite">共 {table.getRowCount()} 条</span>
      <nav aria-label="列表分页" className="flex flex-wrap items-center gap-1">
        <Button variant="ghost" size="icon" aria-label="上一页" disabled={!table.getCanPreviousPage()} onClick={() => go(current - 1)}>
          <ChevronLeft aria-hidden="true" className="size-4" />
        </Button>
        {pages.map((page, index) => (
          <span key={page} className="inline-flex items-center gap-1">
            {index > 0 && page - pages[index - 1] > 1 && <span aria-hidden="true" className="px-1 text-xs text-slate-400">…</span>}
            <Button
              variant={page === current ? 'secondary' : 'ghost'}
              size="icon"
              className="text-xs tabular-nums"
              aria-label={`第 ${page} 页`}
              aria-current={page === current ? 'page' : undefined}
              onClick={() => go(page)}
            >
              {page}
            </Button>
          </span>
        ))}
        <Button variant="ghost" size="icon" aria-label="下一页" disabled={!table.getCanNextPage()} onClick={() => go(current + 1)}>
          <ChevronRight aria-hidden="true" className="size-4" />
        </Button>
        <Select
          ariaLabel="每页条数"
          className="ml-1 h-8 w-25 gap-2"
          options={pageSizes}
          value={String(pageSize)}
          onValueChange={(value) => {
            table.setPageSize(Number(value));
            resetScroll();
          }}
        />
      </nav>
    </div>
  );
}

export function CatalogTable<T extends { id: string }>({
  label, data, columns, groupings, nameOf, searchText, searchPlaceholder, action,
}: CatalogTableProps<T>) {
  const [query, setQuery] = useState('');
  const [groupBy, setGroupBy] = useState(groupings[0]?.column ?? 'none');
  const [pagination, setPagination] = useState({ pageIndex: 0, pageSize: 10 });
  const viewport = useRef<HTMLDivElement>(null);
  const grouping = groupings.find(({ column }) => column === groupBy);
  const needle = query.trim().toLocaleLowerCase();
  const ordered = useMemo(() => {
    const matches = data.filter((row) => !needle || searchText(row).toLocaleLowerCase().includes(needle));
    matches.sort((a, b) => byName.compare(nameOf(a), nameOf(b)));
    // Order whole groups before paginating records so each group stays contiguous across pages.
    const sections = groupRows(matches, grouping?.group);
    return Array.from(sections.values()).sort((a, b) => byName.compare(a.label, b.label)).flatMap(({ rows }) => rows);
  }, [data, grouping, nameOf, needle, searchText]);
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
      columnVisibility: grouping ? { [grouping.column]: false } : {},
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

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2.5">
          <div className="relative min-w-44 flex-1 sm:max-w-72">
            <Search aria-hidden="true" className="pointer-events-none absolute top-2.5 left-3 size-4 text-slate-400" />
            <Input
              className="pl-9"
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
            className="w-auto min-w-28 gap-2"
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
      <div className="overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]">
        <div ref={viewport} className="max-h-[min(64dvh,44rem)] overflow-auto">
          <table aria-label={`${label}列表`} className="w-full min-w-[34rem] border-separate border-spacing-0 text-left text-sm">
            <thead className="sticky top-0 z-10 bg-slate-50 text-xs text-slate-600">
              {table.getHeaderGroups().map((headerGroup) => (
                <tr key={headerGroup.id}>
                  {headerGroup.headers.map((header) => (
                    <th
                      key={header.id}
                      scope="col"
                      className={cn('border-b border-slate-200/80 px-4 py-3 font-medium', header.id === 'actions' && 'text-right')}
                    >
                      {flexRender(header.column.columnDef.header, header.getContext())}
                    </th>
                  ))}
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
                    {needle ? `没有匹配的${label}` : `暂无${label}`}
                  </td>
                </tr>
              </tbody>
            )}
          </table>
        </div>
        {ordered.length > 0 && <CatalogPagination table={table} resetScroll={resetScroll} />}
      </div>
    </div>
  );
}
