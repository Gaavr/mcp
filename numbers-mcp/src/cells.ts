import { ToolError } from "./errors.js";

export type CellInput =
  | string
  | number
  | boolean
  | null
  | { formula: string }
  | { text: string };

const MAX_FORMULA_LENGTH = 16_384;

/**
 * Validate a Numbers formula and return it trimmed.
 *
 * Numbers evaluates formulas using the Mac's regional formula syntax. For
 * example, with a comma decimal separator, function arguments are separated by
 * semicolons: "=SUM(A1; B1)". We deliberately do not rewrite separators because
 * commas can also be decimal separators; we only reject structurally broken
 * input before it reaches Numbers.
 */
export function validateFormula(input: string): string {
  if (typeof input !== "string") {
    throw new ToolError("INVALID_FORMULA", "Formula must be a string starting with \"=\".");
  }
  const formula = input.trim();
  if (!formula.startsWith("=")) {
    throw new ToolError("INVALID_FORMULA", "Formula must start with \"=\", for example \"=SUM(A1:A3)\".");
  }
  if (formula.length < 2) {
    throw new ToolError("INVALID_FORMULA", "Formula is empty after \"=\".");
  }
  if (formula.length > MAX_FORMULA_LENGTH) {
    throw new ToolError("INVALID_FORMULA", `Formula is too long (maximum ${MAX_FORMULA_LENGTH} characters).`);
  }
  for (let i = 0; i < formula.length; i += 1) {
    const code = formula.charCodeAt(i);
    if (code < 32 || code === 127) {
      throw new ToolError("INVALID_FORMULA", "Formula must not contain control characters or line breaks.");
    }
  }

  let depth = 0;
  let inString = false;
  for (let i = 0; i < formula.length; i += 1) {
    const ch = formula[i]!;
    if (inString) {
      if (ch === "\\") {
        i += 1; // escaped string character
      } else if (ch === "\"") {
        inString = false;
      }
      continue;
    }
    if (ch === "\"") {
      inString = true;
    } else if (ch === "(") {
      depth += 1;
    } else if (ch === ")") {
      depth -= 1;
      if (depth < 0) {
        throw new ToolError("INVALID_FORMULA", "Formula has an unmatched closing parenthesis.");
      }
    }
  }
  if (inString) {
    throw new ToolError("INVALID_FORMULA", "Formula has an unterminated string literal.");
  }
  if (depth !== 0) {
    throw new ToolError("INVALID_FORMULA", "Formula has unbalanced parentheses.");
  }
  return formula;
}

/**
 * Encode a typed cell value as one argv token for AppleScript.
 * Every token is passed as a separate process argument, never interpolated
 * into AppleScript source.
 *
 * Prefixes understood by the AppleScript prelude:
 *   M            missing value (clear cell)
 *   Btrue/Bfalse boolean
 *   N<number>    finite number with a dot decimal separator
 *   T<text>      literal text (the script adds Numbers' leading apostrophe)
 *   F<formula>   formula, starting with "="
 */
export function encodeCellInput(input: CellInput): string {
  if (input === null) return "M";
  if (typeof input === "string") return `T${input}`;
  if (typeof input === "boolean") return `B${input ? "true" : "false"}`;
  if (typeof input === "number") {
    if (!Number.isFinite(input)) {
      throw new ToolError("INVALID_CELL_VALUE", "Cell numbers must be finite (NaN and Infinity are not supported).");
    }
    return `N${JSON.stringify(input)}`;
  }
  if (typeof input === "object" && input !== null) {
    if ("formula" in input && Object.keys(input).length === 1) {
      return `F${validateFormula(input.formula)}`;
    }
    if ("text" in input && Object.keys(input).length === 1) {
      if (typeof input.text !== "string") {
        throw new ToolError("INVALID_CELL_VALUE", "text must be a string.");
      }
      return `T${input.text}`;
    }
  }
  throw new ToolError(
    "INVALID_CELL_VALUE",
    "Unsupported cell value. Use a string, finite number, boolean, null, {formula: \"=...\"} or {text: \"...\"}.",
  );
}

/** Whether a token sets a formula (used by the AppleScript writers for rollback ordering). */
export function tokenIsFormula(token: string): boolean {
  return token.startsWith("F");
}

/** Reshape a flat row-major array returned by AppleScript into a 2D array. */
export function reshape<T>(flat: readonly T[], rows: number, columns: number): T[][] {
  if (!Number.isInteger(rows) || !Number.isInteger(columns) || rows < 1 || columns < 1) {
    throw new ToolError("INVALID_SHAPE", "rows and columns must be positive integers.");
  }
  if (flat.length !== rows * columns) {
    throw new ToolError(
      "INVALID_RESPONSE",
      `Expected ${rows * columns} cells from Numbers, received ${flat.length}.`,
    );
  }
  const matrix: T[][] = [];
  for (let r = 0; r < rows; r += 1) {
    matrix.push(flat.slice(r * columns, (r + 1) * columns));
  }
  return matrix;
}

/** Serialize a 2D cell matrix row-major for comparison or tests. */
export function flatten<T>(matrix: readonly (readonly T[])[]): T[] {
  return matrix.flatMap((row) => [...row]);
}

/** Convert a #RRGGBB color to the 16-bit per channel list used by Numbers AppleScript. */
export function hexColorToChannels(hex: string): [number, number, number] {
  const match = /^#?([0-9a-fA-F]{6})$/.exec(hex.trim());
  if (!match) {
    throw new ToolError("INVALID_COLOR", `Invalid color "${hex}". Use a hex color such as "#1A2B3C".`);
  }
  const value = match[1]!;
  const channel = (offset: number): number => Number.parseInt(value.slice(offset, offset + 2), 16) * 257;
  return [channel(0), channel(2), channel(4)];
}

export const FORMATS = [
  "automatic",
  "checkbox",
  "currency",
  "date and time",
  "fraction",
  "number",
  "percent",
  "pop up menu",
  "scientific",
  "slider",
  "stepper",
  "text",
  "duration",
  "rating",
  "numeral system",
] as const;

export const HORIZONTAL_ALIGNMENTS = ["auto align", "left", "center", "right", "justify"] as const;
export const VERTICAL_ALIGNMENTS = ["top", "center", "bottom"] as const;
