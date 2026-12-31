import { ToolError } from "./errors.js";

/** Numbers limits (a single table can have at most 1,000 columns and 1,000,000 rows). */
export const MAX_ROW = 1_000_000;
export const MAX_COLUMN = 1_000;

export interface CellCoord {
  row: number;
  column: number;
}

export interface RangeBounds {
  startRow: number;
  startColumn: number;
  endRow: number;
  endColumn: number;
}

export interface ParsedRange extends RangeBounds {
  /** Normalized A1 notation: "A1" for one cell, "A1:B3" for a rectangle. */
  range: string;
  /** Normalized top-left cell. */
  startCell: string;
  /** Normalized bottom-right cell. */
  endCell: string;
  rows: number;
  columns: number;
  cellCount: number;
  singleCell: boolean;
}

const CELL_PATTERN = /^\$?([A-Za-z]{1,3})\$?([1-9][0-9]{0,6})$/;

/** Convert a 1-based column number to A1 letters. */
export function columnToLetters(column: number): string {
  if (!Number.isInteger(column) || column < 1 || column > MAX_COLUMN) {
    throw new ToolError("INVALID_COLUMN", `Column must be an integer between 1 and ${MAX_COLUMN}.`);
  }
  let n = column;
  let out = "";
  while (n > 0) {
    const rem = (n - 1) % 26;
    out = String.fromCharCode(65 + rem) + out;
    n = Math.floor((n - 1) / 26);
  }
  return out;
}

/** Convert A1 column letters to a 1-based number. */
export function lettersToColumn(letters: string): number {
  if (!/^[A-Za-z]{1,3}$/.test(letters)) {
    throw new ToolError("INVALID_CELL_REFERENCE", `Invalid column letters: "${letters}".`);
  }
  let column = 0;
  for (const ch of letters.toUpperCase()) {
    column = column * 26 + (ch.charCodeAt(0) - 64);
  }
  if (column > MAX_COLUMN) {
    throw new ToolError("INVALID_CELL_REFERENCE", `Column exceeds Numbers limit of ${MAX_COLUMN} columns.`);
  }
  return column;
}

export function formatCellRef(row: number, column: number): string {
  if (!Number.isInteger(row) || row < 1 || row > MAX_ROW) {
    throw new ToolError("INVALID_CELL_REFERENCE", `Row must be an integer between 1 and ${MAX_ROW}.`);
  }
  return `${columnToLetters(column)}${row}`;
}

export function parseCellRef(input: string): { cell: string; row: number; column: number } {
  if (typeof input !== "string") {
    throw new ToolError("INVALID_CELL_REFERENCE", "Cell reference must be a string such as \"A1\".");
  }
  const trimmed = input.trim();
  const match = CELL_PATTERN.exec(trimmed);
  if (!match) {
    throw new ToolError(
      "INVALID_CELL_REFERENCE",
      `Invalid cell reference "${input}". Use A1 notation, for example "A1" or "B12".`,
    );
  }
  const letters = match[1]!.toUpperCase();
  const row = Number(match[2]);
  if (row < 1 || row > MAX_ROW) {
    throw new ToolError("INVALID_CELL_REFERENCE", `Row in "${input}" is outside Numbers limits (1..${MAX_ROW}).`);
  }
  const column = lettersToColumn(letters);
  return { cell: `${letters}${row}`, row, column };
}

export function formatRangeRef(bounds: RangeBounds): string {
  const start = formatCellRef(bounds.startRow, bounds.startColumn);
  const end = formatCellRef(bounds.endRow, bounds.endColumn);
  return start === end ? start : `${start}:${end}`;
}

/**
 * Parse "A1" or "A1:B3" into normalized, ordered rectangle bounds.
 * Whole-column/whole-row references such as "A:A" are intentionally rejected.
 */
export function parseRangeRef(input: string): ParsedRange {
  if (typeof input !== "string" || input.trim() === "") {
    throw new ToolError("INVALID_RANGE", "Range must be a non-empty A1 reference such as \"A1\" or \"A1:C5\".");
  }
  const trimmed = input.trim();
  const parts = trimmed.split(":");
  if (parts.length > 2) {
    throw new ToolError("INVALID_RANGE", `Invalid range "${input}". Use exactly one colon, for example "A1:C5".`);
  }
  const first = parseCellRef(parts[0]!);
  const second = parts.length === 2 ? parseCellRef(parts[1]!) : first;

  const startRow = Math.min(first.row, second.row);
  const endRow = Math.max(first.row, second.row);
  const startColumn = Math.min(first.column, second.column);
  const endColumn = Math.max(first.column, second.column);
  const rows = endRow - startRow + 1;
  const columns = endColumn - startColumn + 1;

  return {
    startRow,
    startColumn,
    endRow,
    endColumn,
    range: formatRangeRef({ startRow, startColumn, endRow, endColumn }),
    startCell: formatCellRef(startRow, startColumn),
    endCell: formatCellRef(endRow, endColumn),
    rows,
    columns,
    cellCount: rows * columns,
    singleCell: rows === 1 && columns === 1,
  };
}

/** Build bounds from a start cell and matrix dimensions. */
export function rangeFromStart(startCell: string, rows: number, columns: number): ParsedRange {
  const start = parseCellRef(startCell);
  const endRow = start.row + rows - 1;
  const endColumn = start.column + columns - 1;
  if (rows < 1 || columns < 1) {
    throw new ToolError("INVALID_RANGE", "Range must contain at least one row and one column.");
  }
  if (endRow > MAX_ROW || endColumn > MAX_COLUMN) {
    throw new ToolError("INVALID_RANGE", "Range exceeds Numbers limits.");
  }
  return parseRangeRef(`${start.cell}:${formatCellRef(endRow, endColumn)}`);
}
