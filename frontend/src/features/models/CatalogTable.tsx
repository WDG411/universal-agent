import { useMemo, useState, type ReactNode } from 'react';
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
  const needle = query.trim().toLocaleLowerCase();

  const dataSource = useMemo(() => {
    const matches = needle
      ? data.filter((row) => searchText(row).toLocaleLowerCase().includes(needle))
      : [...data];
    return matches.sort((a, b) => byName.compare(nameOf(a), nameOf(b)));
  }, [data, nameOf, needle, searchText]);

  return (
    <ConfigProvider locale={zhCN} theme={antdTheme}>
      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-xl border border-[#E2E8F0] bg-white">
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

        <div className="min-h-0 flex-1 overflow-auto">
          <Table<T>
            rowKey="id"
            size="middle"
            columns={columns}
            dataSource={dataSource}
            scroll={{ x: 'max-content' }}
            locale={{ emptyText: needle ? `没有匹配的${label}` : `暂无${label}` }}
            pagination={{
              defaultPageSize: 20,
              showSizeChanger: true,
              pageSizeOptions: ['10', '20', '50', '100'],
              showTotal: (total) => `共 ${total} 条`,
              style: { margin: '12px 16px' },
            }}
          />
        </div>
      </div>
    </ConfigProvider>
  );
}
