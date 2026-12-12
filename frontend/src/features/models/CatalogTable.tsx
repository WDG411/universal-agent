import { useCallback, type ReactNode } from 'react';
import type { ColumnDef } from '@tanstack/react-table';
import { DataTable, type DataTableColumnMeta } from '@/shared/components/ui/DataTable';
import type { TableColumnFilter } from '@/shared/components/ui/ColumnFilter';

export type CatalogColumnMeta = DataTableColumnMeta;

interface CatalogTableProps<T extends { id: string }> {
  label: string;
  data: T[];
  columns: ColumnDef<T, unknown>[];
  filters?: TableColumnFilter<T>[];
  nameOf: (row: T) => string;
  searchText?: (row: T) => string;
  searchPlaceholder?: string;
  action?: ReactNode;
}

const byName = new Intl.Collator('zh-CN', { numeric: true, sensitivity: 'base' });

export function CatalogTable<T extends { id: string }>({
  nameOf,
  ...rest
}: CatalogTableProps<T>) {
  const defaultSortBy = useCallback((a: T, b: T) => byName.compare(nameOf(a), nameOf(b)), [nameOf]);
  const getRowId = useCallback((row: T) => row.id, []);

  return <DataTable {...rest} getRowId={getRowId} defaultSortBy={defaultSortBy} />;
}
