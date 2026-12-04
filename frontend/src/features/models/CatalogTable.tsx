import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ConfigProvider, Table, type TableProps } from 'antd';
import zhCN from 'antd/locale/zh_CN';
import { Search } from 'lucide-react';

interface CatalogTableProps<T extends { id: string }> {
  label: string;
  data: T[];
  columns: NonNullable<TableProps<T>['columns']>;
  nameOf: (row: T) => string;
  searchText: (row: T) => string;
  searchPlaceholder: string;
  action?: ReactNode;
}

const byName = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });
const MIN_BODY_HEIGHT = 320;
const FALLBACK_HEADER_HEIGHT = 47;
const FALLBACK_PAGINATION_HEIGHT = 56;

const antdTheme = {
  token: {
    colorPrimary: '#1D4ED8',
    borderRadius: 8,
    colorBorderSecondary: '#E2E8F0',
    colorText: '#0F172A',
    colorTextSecondary: '#475569',
    fontFamily: 'inherit',
  },
  components: {
    Table: {
      headerBg: '#F8FAFC',
      headerColor: '#475569',
      headerSplitColor: '#E2E8F0',
      rowHoverBg: '#F8FAFC',
      cellPaddingBlock: 12,
      cellPaddingInline: 16,
      headerBorderRadius: 0,
    },
  },
};

export function CatalogTable<T extends { id: string }>({
  label,
  data,
  columns,
  nameOf,
  searchText,
  searchPlaceholder,
  action,
}: CatalogTableProps<T>) {
  const [query, setQuery] = useState('');
  const [scrollY, setScrollY] = useState(MIN_BODY_HEIGHT);
  const [visibleCount, setVisibleCount] = useState<number | null>(null);
  const tableWrapRef = useRef<HTMLDivElement>(null);
  const needle = query.trim().toLocaleLowerCase();

  const dataSource = useMemo(() => {
    const matches = needle
      ? data.filter((row) => searchText(row).toLocaleLowerCase().includes(needle))
      : [...data];
    return matches.sort((a, b) => byName.compare(nameOf(a), nameOf(b)));
  }, [data, nameOf, needle, searchText]);

  const centeredColumns = useMemo(
    () => columns.map((column) => ({ align: 'center' as const, ...column })),
    [columns],
  );

  useEffect(() => {
    setVisibleCount(null);
  }, [dataSource]);

  const effectiveCount = visibleCount ?? dataSource.length;

  useEffect(() => {
    const el = tableWrapRef.current;
    if (!el) return;

    const updateHeight = () => {
      const headerHeight = el.querySelector<HTMLElement>('.ant-table-thead')?.offsetHeight || FALLBACK_HEADER_HEIGHT;
      const paginationHeight = el.querySelector<HTMLElement>('.ant-table-pagination')?.offsetHeight || FALLBACK_PAGINATION_HEIGHT;
      const available = Math.floor(el.clientHeight - headerHeight - paginationHeight);
      setScrollY(Math.max(MIN_BODY_HEIGHT, available));
    };

    updateHeight();
    const observer = new ResizeObserver(updateHeight);
    observer.observe(el);
    return () => observer.disconnect();
  }, [effectiveCount]);

  return (
    <ConfigProvider locale={zhCN} theme={antdTheme}>
      <div className="flex min-h-[480px] min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-[#E2E8F0] px-4 py-3">
          <label className="relative flex min-w-44 max-w-72 flex-1 items-center">
            <Search aria-hidden="true" className="pointer-events-none absolute left-3 size-3.5 text-[#64748B]" />
            <input
              type="search"
              aria-label={`搜索${label}`}
              placeholder={searchPlaceholder}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              className="h-9 w-full rounded-full border border-[#E2E8F0] bg-[#F8FAFC] pr-3 pl-8.5 text-xs text-[#0F172A] placeholder:text-[#64748B] transition-colors focus:border-[#1D4ED8] focus:bg-white focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20"
            />
          </label>
          {action}
        </div>

        <div ref={tableWrapRef} className="flex min-h-0 flex-1 flex-col overflow-hidden">
          <Table<T>
            className="catalog-antd-table min-h-0 flex-1"
            rowKey="id"
            size="middle"
            columns={centeredColumns}
            dataSource={dataSource}
            scroll={{ x: 'max-content', y: scrollY }}
            locale={{ emptyText: needle ? `没有匹配的${label}` : `暂无${label}` }}
            onChange={(_pagination, _filters, _sorter, extra) => {
              setVisibleCount(extra.currentDataSource.length);
            }}
            pagination={{
              defaultPageSize: 20,
              showSizeChanger: true,
              pageSizeOptions: ['10', '20', '50', '100'],
              showTotal: (total) => `共 ${total} 条`,
            }}
          />
          {effectiveCount === 0 && (
            <div className="flex shrink-0 items-center justify-between border-t border-[#E2E8F0] bg-white px-4 py-3 text-xs text-[#64748B]">
              <span>共 0 条</span>
            </div>
          )}
        </div>
      </div>
    </ConfigProvider>
  );
}
