export interface DocumentSummary {
  index: number;
  id: string;
  name: string;
  path: string | null;
  modified: boolean;
  active_sheet: string;
  sheet_count: number;
}

export interface TableMeta {
  index: number;
  name: string;
  row_count: number;
  column_count: number;
  header_row_count: number;
  header_column_count: number;
  footer_row_count: number;
  range: string;
}

export interface SheetStructure {
  index: number;
  name: string;
  active: boolean;
  tables: TableMeta[];
}

export interface DocumentStructure extends DocumentSummary {
  sheets: SheetStructure[];
}

export interface ListDocumentsResult {
  documents: DocumentSummary[];
}

export interface RawRangeResult {
  document_id: string;
  sheet: string;
  table: string;
  range: string;
  rows: number;
  columns: number;
  values: unknown[];
  formulas: (string | null)[] | null;
  formatted_values: (string | null)[] | null;
}
