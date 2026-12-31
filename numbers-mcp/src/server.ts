import fs from "node:fs";
import path from "node:path";
import { randomBytes } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import type { CallToolResult, ToolAnnotations } from "@modelcontextprotocol/sdk/types.js";
import { z } from "zod";
import {
  FORMATS,
  HORIZONTAL_ALIGNMENTS,
  VERTICAL_ALIGNMENTS,
  encodeCellInput,
  flatten,
  reshape,
  validateFormula,
  type CellInput,
} from "./cells.js";
import {
  MAX_COLUMN,
  MAX_ROW,
  parseCellRef,
  parseRangeRef,
  rangeFromStart,
} from "./a1.js";
import * as AS from "./applescript/index.js";
import type { AppleScriptProgram } from "./applescript/index.js";
import { ConfirmationManager, confirmationError, hashToolArgs } from "./confirmation.js";
import { loadConfig, type ServerConfig } from "./config.js";
import { ToolError, isToolError, toToolError } from "./errors.js";
import { SERVER_INSTRUCTIONS } from "./instructions.js";
import { LaunchServicesOpener, type SpreadsheetOpener } from "./launcher.js";
import { SerialQueue } from "./mutex.js";
import { PathPolicy, type ResolvedWritePath } from "./paths.js";
import { OsascriptRunner, type AppleScriptRunner } from "./runner.js";
import type {
  DocumentStructure,
  DocumentSummary,
  ListDocumentsResult,
  RawRangeResult,
  SheetStructure,
  TableMeta,
} from "./types.js";

export const SERVER_NAME = "numbers-mcp";
export const SERVER_VERSION = "1.0.0";

export interface NumbersServerOptions {
  config?: ServerConfig;
  runner?: AppleScriptRunner;
  pathPolicy?: PathPolicy;
  confirmations?: ConfirmationManager;
  opener?: SpreadsheetOpener;
}

export interface NumbersServerHandle {
  mcpServer: McpServer;
  config: ServerConfig;
  runner: AppleScriptRunner;
  pathPolicy: PathPolicy;
  confirmations: ConfirmationManager;
  opener: SpreadsheetOpener;
}

// ---------------------------------------------------------------------------
// Shared zod fields and helpers
// ---------------------------------------------------------------------------

const noControlCharacters = (value: string): boolean => !/[\u0000-\u001f\u007f]/.test(value);

const documentRefSchema = z
  .string()
  .trim()
  .min(1)
  .max(512)
  .optional()
  .describe(
    "Open document ID from numbers_list_documents, or its exact name when unique. Omit to use the frontmost open document.",
  );

const sheetRefSchema = z
  .string()
  .trim()
  .min(1)
  .max(255)
  .optional()
  .describe("Sheet name. Omit to use the document's active sheet.");

const tableRefSchema = z
  .string()
  .trim()
  .min(1)
  .max(255)
  .optional()
  .describe("Table name on the sheet. Omit to use the first table on the sheet.");

const nameSchema = z
  .string()
  .trim()
  .min(1)
  .max(255)
  .refine(noControlCharacters, "Names must not contain control characters.");

const confirmTokenSchema = z
  .string()
  .trim()
  .min(1)
  .max(256)
  .optional()
  .describe(
    "Single-use token from a previous confirmation_required response for the exact same arguments. Never guess or reuse a token.",
  );

const cellValueSchema = z
  .union([
    z.string(),
    z.number(),
    z.boolean(),
    z.null(),
    z
      .object({
        formula: z.string().describe("Formula text starting with '=', e.g. \"=SUM(B2:B10)\"."),
      })
      .strict(),
    z
      .object({
        text: z.string().describe("Literal text, even if it starts with '=' or looks numeric."),
      })
      .strict(),
  ])
  .describe(
    "A string is stored as literal text (never as a formula or number). A finite number is numeric; a boolean is a real boolean where the cell format allows it; null clears the cell; {formula:\"=...\"} sets a formula; {text:\"...\"} is an explicit literal-text wrapper.",
  );

const rangeCellSchema = z.string().trim().min(1).describe("A1 reference for one cell or a range, e.g. \"B2\" or \"A1:D20\".");

const headerCountSchema = z.number().int().min(0).max(5);

const COUNT_LIMIT_RELATIVE = 250;
const COUNT_LIMIT_APPEND_ROWS = 10_000;
const COUNT_LIMIT_APPEND_COLUMNS = MAX_COLUMN;

function jsonOk(data: unknown): CallToolResult {
  return { content: [{ type: "text", text: JSON.stringify(data) }] };
}

function errorResult(error: unknown): CallToolResult {
  return {
    isError: true,
    content: [{ type: "text", text: JSON.stringify({ error: toToolError(error).toJSON() }) }],
  };
}

function describeOutputKind(format: "csv" | "xlsx", totalTables: number): "file" | "directory" {
  if (format === "xlsx") return "file";
  return totalTables <= 1 ? "file" : "directory";
}

function totalTableCount(structure: DocumentStructure): number {
  return structure.sheets.reduce((sum, sheet) => sum + sheet.tables.length, 0);
}

function normalizeHexColor(input: string): string {
  const match = /^#?([0-9a-fA-F]{6})$/.exec(input.trim());
  if (!match) {
    throw new ToolError("INVALID_COLOR", `Invalid color "${input}". Use a hex color such as "#1A2B3C".`);
  }
  return `#${match[1]!.toUpperCase()}`;
}

function canonicalPathIfExists(filePath: string): string {
  try {
    return fs.realpathSync(filePath);
  } catch {
    return path.resolve(filePath);
  }
}

function collectOutputFiles(targetPath: string): {
  kind: "file" | "directory";
  files: { path: string; relative_path: string; size_bytes: number }[];
} {
  const st = fs.statSync(targetPath);
  if (st.isFile()) {
    return {
      kind: "file",
      files: [{ path: targetPath, relative_path: path.basename(targetPath), size_bytes: st.size }],
    };
  }
  if (!st.isDirectory()) {
    throw new ToolError("EXPORT_FAILED", `Export produced an unsupported file type at "${targetPath}".`);
  }
  const files: { path: string; relative_path: string; size_bytes: number }[] = [];
  const walk = (dir: string, prefix: string): void => {
    const entries = fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name));
    for (const entry of entries) {
      const abs = path.join(dir, entry.name);
      const rel = prefix ? path.join(prefix, entry.name) : entry.name;
      if (entry.isDirectory()) {
        walk(abs, rel);
      } else if (entry.isFile()) {
        files.push({ path: abs, relative_path: rel, size_bytes: fs.statSync(abs).size });
      }
    }
  };
  walk(targetPath, "");
  return { kind: "directory", files };
}

export function createNumbersServer(options: NumbersServerOptions = {}): NumbersServerHandle {
  const config = options.config ?? loadConfig();
  const runner = options.runner ?? new OsascriptRunner({ timeoutMs: config.timeoutMs, debug: config.debug });
  const pathPolicy = options.pathPolicy ?? new PathPolicy(config.allowedDirs);
  const confirmations = options.confirmations ?? new ConfirmationManager({ ttlMs: config.confirmationTtlMs });
  const opener = options.opener ?? new LaunchServicesOpener({ timeoutMs: config.timeoutMs });
  const queue = new SerialQueue();

  const mcpServer = new McpServer(
    { name: SERVER_NAME, version: SERVER_VERSION },
    {
      instructions: SERVER_INSTRUCTIONS,
      // Bound the amount of JSON parsed per tool call before zod validation runs.
      maxToolInputElements: Math.max(5_000, config.maxCells * 5 + 2_000),
    },
  );

  // -------------------------------------------------------------------------
  // Internal execution helpers
  // -------------------------------------------------------------------------

  async function runProgram<T>(operation: string, program: AppleScriptProgram): Promise<T> {
    return runner.run<T>({ operation, script: program.script, args: program.args });
  }

  async function listDocuments(): Promise<DocumentSummary[]> {
    const result = await runProgram<ListDocumentsResult>("list_documents", AS.listDocumentsProgram());
    return result.documents;
  }

  function matchDocument(docs: DocumentSummary[], ref: string | undefined): DocumentSummary {
    if (docs.length === 0) {
      throw new ToolError("NO_DOCUMENT", "No open Numbers documents. Create or open a document first.");
    }
    if (ref === undefined || ref === "") return docs[0]!;
    const byId = docs.find((doc) => doc.id === ref);
    if (byId) return byId;
    const byName = docs.filter((doc) => doc.name === ref);
    if (byName.length === 1) return byName[0]!;
    if (byName.length > 1) {
      throw new ToolError(
        "AMBIGUOUS_DOCUMENT",
        `Multiple open documents are named "${ref}". Pass document_id from numbers_list_documents.`,
        { details: { matches: byName.map((doc) => ({ id: doc.id, name: doc.name, path: doc.path })) } },
      );
    }
    throw new ToolError(
      "DOCUMENT_NOT_FOUND",
      `No open document matches "${ref}". Open documents: ${docs.map((doc) => doc.name).join(", ")}.`,
      { details: { open_documents: docs.map((doc) => ({ id: doc.id, name: doc.name })) } },
    );
  }

  async function resolveDocument(ref: string | undefined): Promise<DocumentSummary> {
    return matchDocument(await listDocuments(), ref);
  }

  async function getStructure(ref: string | undefined): Promise<DocumentStructure> {
    return runProgram<DocumentStructure>("get_document_structure", AS.getDocumentStructureProgram(ref ?? ""));
  }

  function matchSheet(structure: DocumentStructure, sheetRef: string | undefined): SheetStructure {
    if (structure.sheets.length === 0) {
      throw new ToolError("SHEET_NOT_FOUND", `Document "${structure.name}" has no sheets.`);
    }
    if (sheetRef === undefined || sheetRef === "") {
      return structure.sheets.find((sheet) => sheet.active) ?? structure.sheets[0]!;
    }
    const sheet = structure.sheets.find((item) => item.name === sheetRef);
    if (!sheet) {
      throw new ToolError(
        "SHEET_NOT_FOUND",
        `Sheet "${sheetRef}" not found in document "${structure.name}". Sheets: ${structure.sheets.map((item) => item.name).join(", ")}.`,
        { details: { sheets: structure.sheets.map((item) => item.name) } },
      );
    }
    return sheet;
  }

  function matchTable(sheet: SheetStructure, tableRef: string | undefined): TableMeta {
    if (sheet.tables.length === 0) {
      throw new ToolError("NO_TABLE", `Sheet "${sheet.name}" has no tables.`);
    }
    if (tableRef === undefined || tableRef === "") return sheet.tables[0]!;
    const matches = sheet.tables.filter((table) => table.name === tableRef);
    if (matches.length === 1) return matches[0]!;
    if (matches.length > 1) {
      throw new ToolError(
        "AMBIGUOUS_TABLE",
        `Multiple tables on sheet "${sheet.name}" are named "${tableRef}".`,
      );
    }
    throw new ToolError(
      "TABLE_NOT_FOUND",
      `Table "${tableRef}" not found on sheet "${sheet.name}". Tables: ${sheet.tables.map((item) => item.name).join(", ")}.`,
      { details: { tables: sheet.tables.map((item) => item.name) } },
    );
  }

  function documentPreview(doc: { id: string; name: string; path: string | null; modified?: boolean }): Record<string, unknown> {
    return {
      id: doc.id,
      name: doc.name,
      path: doc.path,
      ...(doc.modified === undefined ? {} : { modified: doc.modified }),
    };
  }

  /**
   * Real confirmation gate for destructive tools.
   * Returns null when execution may proceed; otherwise returns the tool result
   * (cancelled or confirmation_required) and the caller must stop.
   */
  async function confirmationGate(
    toolName: string,
    args: Record<string, unknown>,
    preview: Record<string, unknown>,
    summary: string,
  ): Promise<CallToolResult | null> {
    const argsHash = hashToolArgs(args);
    const providedToken = typeof args.confirm_token === "string" ? args.confirm_token : undefined;
    if (providedToken) {
      const consumed = confirmations.consume(toolName, argsHash, providedToken);
      if (!consumed.ok) throw confirmationError(consumed);
      return null;
    }

    const capabilities = mcpServer.server.getClientCapabilities();
    if (config.elicitationEnabled && capabilities?.elicitation?.form) {
      try {
        const message = `${summary}\n\n${JSON.stringify(preview, null, 2)}\n\nConfirm this destructive Numbers operation?`;
        const response = await mcpServer.server.elicitInput({
          mode: "form",
          message,
          requestedSchema: { type: "object", properties: {} },
        });
        if (response.action === "accept") return null;
        return jsonOk({
          status: "cancelled",
          action: response.action,
          message: "The user did not confirm the operation. No changes were made.",
        });
      } catch (error) {
        if (config.debug) {
          console.error(`[numbers-mcp] elicitation unavailable for ${toolName}: ${(error as Error).message}`);
        }
        // Fall through to the two-step token flow for clients without working elicitation.
      }
    }

    const ticket = confirmations.issue(toolName, argsHash, preview);
    return jsonOk({
      status: "confirmation_required",
      message:
        "This is a destructive operation and NOTHING has been changed yet. Show this preview to the user. After the user explicitly approves, repeat the exact same call with identical arguments plus confirm_token.",
      confirmation_token: ticket.token,
      expires_at: ticket.expires_at,
      expires_at_unix_ms: new Date(ticket.expires_at).getTime(),
      expires_in_seconds: ticket.expires_in_seconds,
      preview,
    });
  }

  // -------------------------------------------------------------------------
  // Tool registration wrapper
  // -------------------------------------------------------------------------

  type ToolDef<S extends z.ZodType> = {
    title: string;
    description: string;
    inputSchema: S;
    annotations?: ToolAnnotations;
  };

  function register<S extends z.ZodType>(
    name: string,
    def: ToolDef<S>,
    handler: (args: z.infer<S>) => Promise<CallToolResult>,
  ): void {
    mcpServer.registerTool(
      name,
      {
        title: def.title,
        description: def.description,
        inputSchema: def.inputSchema,
        annotations: {
          openWorldHint: false,
          ...def.annotations,
        },
      },
      (async (args: unknown): Promise<CallToolResult> => {
        try {
          return await queue.run(() => handler(args as z.infer<S>));
        } catch (error) {
          if (config.debug) {
            const toolError = toToolError(error);
            console.error(`[numbers-mcp] tool ${name} failed [${toolError.code}]: ${toolError.message}`);
          }
          return errorResult(error);
        }
      }) as never,
    );
  }

  async function readRangeNormalized(
    rangeInput: string,
    refs: { document_id?: string; sheet?: string; table?: string },
    includeFormulas: boolean,
    includeFormatted: boolean,
  ): Promise<{
    document_id: string;
    sheet: string;
    table: string;
    range: string;
    rows: number;
    columns: number;
    values: unknown[][];
    formulas: (string | null)[][] | null;
    formatted_values: (string | null)[][] | null;
  }> {
    const parsed = parseRangeRef(rangeInput);
    if (parsed.cellCount > config.maxCells) {
      throw new ToolError(
        "RANGE_TOO_LARGE",
        `Range ${parsed.range} contains ${parsed.cellCount} cells; the current limit is ${config.maxCells}. Request a smaller range and paginate.`,
        { details: { cells: parsed.cellCount, max_cells: config.maxCells } },
      );
    }
    const raw = await runProgram<RawRangeResult>(
      "read_range",
      AS.readRangeProgram({
        docRef: refs.document_id ?? "",
        sheetRef: refs.sheet ?? "",
        tableRef: refs.table ?? "",
        range: parsed.range,
        startRow: parsed.startRow,
        startColumn: parsed.startColumn,
        endRow: parsed.endRow,
        endColumn: parsed.endColumn,
        includeFormulas,
        includeFormatted,
      }),
    );
    const values = reshape(raw.values, raw.rows, raw.columns);
    const formulas = raw.formulas === null ? null : reshape(raw.formulas, raw.rows, raw.columns);
    const formatted = raw.formatted_values === null ? null : reshape(raw.formatted_values, raw.rows, raw.columns);
    return {
      document_id: raw.document_id,
      sheet: raw.sheet,
      table: raw.table,
      range: raw.range,
      rows: raw.rows,
      columns: raw.columns,
      values,
      formulas,
      formatted_values: formatted,
    };
  }

  // -------------------------------------------------------------------------
  // Documents
  // -------------------------------------------------------------------------

  register(
    "numbers_list_documents",
    {
      title: "List open Numbers documents",
      description:
        "Lists every open Numbers document with its unique ID, display name, file path (null if unsaved), modified flag, active sheet and sheet count. Does not change anything.",
      inputSchema: z.object({}),
      annotations: { readOnlyHint: true, destructiveHint: false, idempotentHint: true },
    },
    async () => jsonOk({ documents: await listDocuments() }),
  );

  register(
    "numbers_get_document_structure",
    {
      title: "Get workbook structure",
      description:
        "Returns a document's metadata and hierarchy: every sheet (with its active flag) and every table with index, dimensions, header row/column counts, footer row count and A1 range. Use this to discover sheet and table names before editing. Does not read cell values.",
      inputSchema: z.object({ document_id: documentRefSchema }),
      annotations: { readOnlyHint: true, destructiveHint: false, idempotentHint: true },
    },
    async (args) => jsonOk(await getStructure(args.document_id)),
  );

  register(
    "numbers_create_document",
    {
      title: "Create a Numbers document",
      description:
        "Creates a new Numbers document, optionally from one of the installed templates (for example \"Blank\" or \"Personal Budget\"). If path is given (inside the allowed directories, .numbers is appended when no extension is present), the new document is saved there immediately; the file must not already exist. Without path, Numbers autosaves it in its default location. Returns the new document summary.",
      inputSchema: z.object({
        template: z
          .string()
          .trim()
          .min(1)
          .max(120)
          .refine(noControlCharacters, "Template name must not contain control characters.")
          .optional()
          .describe("Installed Numbers template name. Omit for a blank default document."),
        path: z
          .string()
          .trim()
          .min(1)
          .max(4096)
          .optional()
          .describe("Destination .numbers path inside the allowed directories. The file must not exist."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    },
    async (args) => {
      let target: ResolvedWritePath | undefined;
      if (args.path !== undefined) {
        target = pathPolicy.resolveForWrite(args.path, {
          extension: ".numbers",
          appendExtensionIfMissing: true,
        });
        if (target.exists) {
          throw new ToolError(
            "FILE_EXISTS",
            `Target already exists: "${target.path}". numbers_create_document never overwrites an existing file; choose a new filename.`,
            { details: { path: target.path, existing_kind: target.existingKind } },
          );
        }
        pathPolicy.ensureParentDirectory(target.path);
      }
      const result = await runProgram<Record<string, unknown>>(
        "create_document",
        AS.createDocumentProgram(args.template ?? "", target?.path ?? ""),
      );
      return jsonOk({
        ...result,
        saved_to: target ? target.path : null,
      });
    },
  );

  register(
    "numbers_open_document",
    {
      title: "Open a Numbers document",
      description:
        "Opens an existing native .numbers file from the allowed directories. If the document is already open, returns it with already_open=true instead of opening a duplicate. Returns the document summary.",
      inputSchema: z.object({
        path: z.string().trim().min(1).max(4096).describe("Existing .numbers file inside the allowed directories."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) => {
      const resolved = pathPolicy.resolveForRead(args.path, { expectKind: "file", extensions: [".numbers"] });
      return jsonOk(await runProgram("open_document", AS.openDocumentProgram(resolved.path)));
    },
  );

  register(
    "numbers_save_document",
    {
      title: "Save a Numbers document",
      description:
        "Saves a document. Without path, saves in place (the document must already have a file). With path: for a new document, performs its first save and binds it to that .numbers file; for an already-saved document, writes a copy to path using Numbers' 'save in' behavior without changing its current file association. The .numbers extension is appended if missing. Overwriting an existing file requires confirmation (elicitation or confirm_token); affected tool calls return confirmation_required with a preview first.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        path: z
          .string()
          .trim()
          .min(1)
          .max(4096)
          .optional()
          .describe("Destination .numbers path inside the allowed directories. Omit to save in place."),
        confirm_token: confirmTokenSchema,
      }),
      annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: true },
    },
    async (args) => {
      const doc = await resolveDocument(args.document_id);
      if (args.path === undefined) {
        if (!doc.path) {
          throw new ToolError(
            "NO_PATH",
            `Document "${doc.name}" has no file path yet. Pass path ending in .numbers to save it for the first time.`,
          );
        }
        return jsonOk(await runProgram("save_document", AS.saveDocumentProgram(doc.id, "")));
      }

      const resolved = pathPolicy.resolveForWrite(args.path, {
        extension: ".numbers",
        appendExtensionIfMissing: true,
      });
      if (resolved.exists && resolved.existingKind !== "file") {
        throw new ToolError(
          "TARGET_NOT_A_FILE",
          `Save target "${resolved.path}" already exists and is a ${resolved.existingKind ?? "special file"}, not a regular file.`,
          { details: { path: resolved.path, existing_kind: resolved.existingKind } },
        );
      }
      const sameAsCurrent = doc.path !== null && canonicalPathIfExists(doc.path) === resolved.path;
      if (resolved.exists && !sameAsCurrent) {
        const isFirstSave = doc.path === null;
        const gate = await confirmationGate(
          "numbers_save_document",
          args as Record<string, unknown>,
          {
            action: isFirstSave ? "first_save_overwrite_existing_file" : "save_copy_overwrite_existing_file",
            document: documentPreview(doc),
            target_path: resolved.path,
            existing_kind: resolved.existingKind,
            resulting_document_path: isFirstSave ? resolved.path : doc.path,
            warning: isFirstSave
              ? "The existing file at target_path will be replaced by the new document."
              : "The existing file at target_path will be replaced by a copy. The open document stays associated with its current file.",
          },
          isFirstSave
            ? `Save new document "${doc.name}" over the existing file "${resolved.path}"?`
            : `Save a copy of "${doc.name}" over the existing file "${resolved.path}"?`,
        );
        if (gate) return gate;
      }
      if (!resolved.exists) pathPolicy.ensureParentDirectory(resolved.path);
      const result = await runProgram<Record<string, unknown>>(
        "save_document",
        AS.saveDocumentProgram(doc.id, resolved.path),
      );
      return jsonOk({ ...result, target_path: resolved.path });
    },
  );

  register(
    "numbers_close_document",
    {
      title: "Close a Numbers document",
      description:
        "Closes a document. With save=false (default), closing a modified document discards unsaved changes and is destructive: it requires confirmation (elicitation or confirm_token). Closing a clean document needs no confirmation. With save=true, Numbers saves first; a modified document with no file path cannot be closed this way (save it explicitly first).",
      inputSchema: z.object({
        document_id: z.string().trim().min(1).max(512).describe("Document ID from numbers_list_documents."),
        save: z
          .boolean()
          .default(false)
          .describe("Save pending changes before closing. Default false: modified documents need discard confirmation."),
        confirm_token: confirmTokenSchema,
      }),
      annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: true },
    },
    async (args) => {
      const doc = await resolveDocument(args.document_id);
      if (args.save && doc.modified && !doc.path) {
        throw new ToolError(
          "UNSAVED_DOCUMENT",
          `Document "${doc.name}" is modified but has no file path. Save it with numbers_save_document(path=...) first, or close without saving (which requires discard confirmation).`,
        );
      }
      if (!args.save && doc.modified) {
        const gate = await confirmationGate(
          "numbers_close_document",
          args as Record<string, unknown>,
          {
            action: "close_without_saving",
            document: documentPreview(doc),
            warning: "Unsaved changes in this document will be permanently discarded.",
          },
          `Close "${doc.name}" WITHOUT saving? Unsaved changes will be discarded.`,
        );
        if (gate) return gate;
      }
      return jsonOk(await runProgram("close_document", AS.closeDocumentProgram(doc.id, args.save)));
    },
  );

  // -------------------------------------------------------------------------
  // Sheets
  // -------------------------------------------------------------------------

  register(
    "numbers_set_active_sheet",
    {
      title: "Activate a sheet",
      description:
        "Makes the named sheet the active sheet of its document (changes the Numbers UI selection only; no cell data is modified). Useful before showing the workbook to the user.",
      inputSchema: z.object({ document_id: documentRefSchema, sheet: nameSchema.describe("Sheet to activate.") }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) =>
      jsonOk(await runProgram("set_active_sheet", AS.setActiveSheetProgram(args.document_id ?? "", args.sheet))),
  );

  register(
    "numbers_create_sheet",
    {
      title: "Create a sheet",
      description:
        "Adds a new sheet at the end of a document. Numbers automatically creates one default table on the new sheet (scripting cannot add additional tables to an existing sheet; use numbers_create_table for a configured table on a new sheet). Optionally renames the default table.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        name: nameSchema.describe("Name for the new sheet. Must not already exist in the document."),
        table_name: nameSchema.optional().describe("Optional new name for the sheet's automatically created default table."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    },
    async (args) =>
      jsonOk(
        await runProgram(
          "create_sheet",
          AS.createSheetProgram({
            docRef: args.document_id ?? "",
            sheetName: args.name,
            tableName: args.table_name ?? "",
            rowCount: "",
            columnCount: "",
            headerRowCount: "",
            headerColumnCount: "",
            footerRowCount: "",
          }),
        ),
      ),
  );

  register(
    "numbers_create_table",
    {
      title: "Create a table (on a new sheet)",
      description:
        "Creates a new sheet and configures its automatically created table with a name, dimensions and header/footer layout. Numbers' AppleScript dictionary does not allow inserting a table into an existing sheet (make new table fails with 'Unsupported document item'), so this tool creates the table together with a new sheet. Header rows/columns and footer rows are each 0..5; at least one body row and one body column are required.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: nameSchema.describe("Name of the new sheet that will contain the table. Must not already exist."),
        table: nameSchema.describe("Name for the new table."),
        row_count: z.number().int().min(1).max(MAX_ROW).default(10).describe("Total rows (headers + body + footer). Default 10."),
        column_count: z.number().int().min(1).max(MAX_COLUMN).default(5).describe("Total columns (headers + body). Default 5."),
        header_row_count: headerCountSchema.default(1).describe("Header rows (0..5). Default 1."),
        header_column_count: headerCountSchema.default(0).describe("Header columns (0..5). Default 0."),
        footer_row_count: headerCountSchema.default(0).describe("Footer rows (0..5). Default 0."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    },
    async (args) => {
      if (args.row_count < args.header_row_count + args.footer_row_count + 1) {
        throw new ToolError(
          "INVALID_TABLE_DIMENSIONS",
          `row_count (${args.row_count}) must leave at least one body row after ${args.header_row_count} header row(s) and ${args.footer_row_count} footer row(s).`,
        );
      }
      if (args.column_count < args.header_column_count + 1) {
        throw new ToolError(
          "INVALID_TABLE_DIMENSIONS",
          `column_count (${args.column_count}) must leave at least one body column after ${args.header_column_count} header column(s).`,
        );
      }
      return jsonOk(
        await runProgram(
          "create_table",
          AS.createSheetProgram({
            docRef: args.document_id ?? "",
            sheetName: args.sheet,
            tableName: args.table,
            rowCount: String(args.row_count),
            columnCount: String(args.column_count),
            headerRowCount: String(args.header_row_count),
            headerColumnCount: String(args.header_column_count),
            footerRowCount: String(args.footer_row_count),
          }),
        ),
      );
    },
  );

  register(
    "numbers_rename_sheet",
    {
      title: "Rename a sheet",
      description: "Renames a sheet. Fails if another sheet already has the new name. Formulas and table names are not changed.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: nameSchema.describe("Current sheet name."),
        new_name: nameSchema.describe("New sheet name."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) =>
      jsonOk(await runProgram("rename_sheet", AS.renameSheetProgram(args.document_id ?? "", args.sheet, args.new_name))),
  );

  register(
    "numbers_delete_sheet",
    {
      title: "Delete a sheet (destructive)",
      description:
        "PERMANENTLY deletes a sheet and all tables/cells on it. The last remaining sheet cannot be deleted. Requires confirmation: the first call without confirm_token returns a preview plus confirmation_required (or asks via MCP elicitation when supported) and deletes nothing; repeat the identical call with confirm_token only after the user approves.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: nameSchema.describe("Sheet to delete."),
        confirm_token: confirmTokenSchema,
      }),
      annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: false },
    },
    async (args) => {
      const structure = await getStructure(args.document_id);
      const sheet = matchSheet(structure, args.sheet);
      if (structure.sheets.length <= 1) {
        throw new ToolError("LAST_SHEET", "Cannot delete the only sheet in a document.");
      }
      const gate = await confirmationGate(
        "numbers_delete_sheet",
        args as Record<string, unknown>,
        {
          action: "delete_sheet",
          document: documentPreview(structure),
          sheet: { name: sheet.name, index: sheet.index, tables: sheet.tables.map((table) => table.name) },
          remaining_sheets: structure.sheets.length - 1,
          warning: "The sheet and every table and cell on it will be permanently deleted.",
        },
        `Permanently delete sheet "${sheet.name}" from "${structure.name}"?`,
      );
      if (gate) return gate;
      return jsonOk(await runProgram("delete_sheet", AS.deleteSheetProgram(structure.id, sheet.name)));
    },
  );

  // -------------------------------------------------------------------------
  // Tables
  // -------------------------------------------------------------------------

  register(
    "numbers_rename_table",
    {
      title: "Rename a table",
      description: "Renames a table on a sheet. Fails if another table on the same sheet already has the new name.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        new_name: nameSchema.describe("New table name."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) =>
      jsonOk(
        await runProgram(
          "rename_table",
          AS.renameTableProgram(args.document_id ?? "", args.sheet ?? "", args.table ?? "", args.new_name),
        ),
      ),
  );

  register(
    "numbers_update_table",
    {
      title: "Edit table structure (resize/headers)",
      description:
        "Updates a table's name, dimensions and header/footer counts. Any omitted property stays unchanged. Rows/columns settings are totals including headers and footers (headers/footers 0..5; at least one body row and one body column must remain). Growing adds empty rows/columns. SHRINKING row_count or column_count permanently discards cells in removed rows/columns and therefore requires confirmation (preview + confirm_token, or MCP elicitation); non-shrinking changes need no confirmation.",
      inputSchema: z
        .object({
          document_id: documentRefSchema,
          sheet: sheetRefSchema,
          table: tableRefSchema,
          new_name: nameSchema.optional().describe("Optional new table name."),
          row_count: z.number().int().min(1).max(MAX_ROW).optional().describe("New total row count."),
          column_count: z.number().int().min(1).max(MAX_COLUMN).optional().describe("New total column count."),
          header_row_count: headerCountSchema.optional().describe("New header row count (0..5)."),
          header_column_count: headerCountSchema.optional().describe("New header column count (0..5)."),
          footer_row_count: headerCountSchema.optional().describe("New footer row count (0..5)."),
          confirm_token: confirmTokenSchema,
        })
        .refine(
          (value) =>
            value.new_name !== undefined ||
            value.row_count !== undefined ||
            value.column_count !== undefined ||
            value.header_row_count !== undefined ||
            value.header_column_count !== undefined ||
            value.footer_row_count !== undefined,
          { message: "Provide at least one table property to change." },
        ),
      annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: true },
    },
    async (args) => {
      const structure = await getStructure(args.document_id);
      const sheet = matchSheet(structure, args.sheet);
      const table = matchTable(sheet, args.table);
      const targetRows = args.row_count ?? table.row_count;
      const targetCols = args.column_count ?? table.column_count;
      const targetHR = args.header_row_count ?? table.header_row_count;
      const targetHC = args.header_column_count ?? table.header_column_count;
      const targetFR = args.footer_row_count ?? table.footer_row_count;

      if (targetRows < targetHR + targetFR + 1) {
        throw new ToolError(
          "INVALID_TABLE_DIMENSIONS",
          `row_count ${targetRows} is too small for ${targetHR} header row(s) + ${targetFR} footer row(s) + at least one body row.`,
        );
      }
      if (targetCols < targetHC + 1) {
        throw new ToolError(
          "INVALID_TABLE_DIMENSIONS",
          `column_count ${targetCols} is too small for ${targetHC} header column(s) + at least one body column.`,
        );
      }
      if (args.new_name !== undefined && args.new_name !== table.name) {
        const conflict = sheet.tables.find((item) => item.name !== table.name && item.name === args.new_name);
        if (conflict) {
          throw new ToolError("TABLE_ALREADY_EXISTS", `A table named "${args.new_name}" already exists on sheet "${sheet.name}".`);
        }
      }

      const shrinking = targetRows < table.row_count || targetCols < table.column_count;
      if (shrinking) {
        const gate = await confirmationGate(
          "numbers_update_table",
          args as Record<string, unknown>,
          {
            action: "shrink_table",
            document: documentPreview(structure),
            sheet: sheet.name,
            table: {
              current: {
                name: table.name,
                row_count: table.row_count,
                column_count: table.column_count,
                header_row_count: table.header_row_count,
                header_column_count: table.header_column_count,
                footer_row_count: table.footer_row_count,
              },
              target: {
                name: args.new_name ?? table.name,
                row_count: targetRows,
                column_count: targetCols,
                header_row_count: targetHR,
                header_column_count: targetHC,
                footer_row_count: targetFR,
              },
            },
            rows_removed: Math.max(0, table.row_count - targetRows),
            columns_removed: Math.max(0, table.column_count - targetCols),
            warning: "Cells in removed rows/columns will be permanently discarded. Header/footer changes may also reclassify rows/columns.",
          },
          `Shrink table "${table.name}" on sheet "${sheet.name}" from ${table.row_count}×${table.column_count} to ${targetRows}×${targetCols}? Cells outside the new dimensions will be lost.`,
        );
        if (gate) return gate;
      }

      return jsonOk(
        await runProgram(
          "update_table",
          AS.updateTableProgram({
            docRef: structure.id,
            sheetRef: sheet.name,
            tableRef: table.name,
            newName: args.new_name !== undefined && args.new_name !== table.name ? args.new_name : "",
            targetRowCount: String(targetRows),
            targetColumnCount: String(targetCols),
            targetHeaderRowCount: String(targetHR),
            targetHeaderColumnCount: String(targetHC),
            targetFooterRowCount: String(targetFR),
          }),
        ),
      );
    },
  );

  // -------------------------------------------------------------------------
  // Cells and formulas
  // -------------------------------------------------------------------------

  register(
    "numbers_read_cell",
    {
      title: "Read a cell",
      description:
        "Reads one cell and returns its raw value (string, number, boolean, null for empty; dates as local ISO-like text), its regionally formatted value and its formula text (null when not a formula). Does not modify the document.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        cell: z.string().trim().min(1).describe("Cell in A1 notation, e.g. \"B2\"."),
      }),
      annotations: { readOnlyHint: true, destructiveHint: false, idempotentHint: true },
    },
    async (args) => {
      const cell = parseCellRef(args.cell);
      return jsonOk(
        await runProgram(
          "read_cell",
          AS.readCellProgram(args.document_id ?? "", args.sheet ?? "", args.table ?? "", cell.cell, cell.row, cell.column),
        ),
      );
    },
  );

  register(
    "numbers_read_range",
    {
      title: "Read a range of cells",
      description:
        `Reads a rectangular A1 range in one optimized AppleScript call and returns row-major 2D matrices: values always, formulas and/or regionally formatted_values when requested (otherwise those fields are null). Maximum ${config.maxCells} cells per call; paginate larger tables. Empty cells are null; dates are local ISO-like strings. Does not modify the document.`,
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        range: rangeCellSchema,
        include_formulas: z.boolean().default(false).describe("Also return a 2D matrix of formula strings (null where not a formula)."),
        include_formatted: z
          .boolean()
          .default(false)
          .describe("Also return a 2D matrix of Numbers' regionally formatted display strings."),
      }),
      annotations: { readOnlyHint: true, destructiveHint: false, idempotentHint: true },
    },
    async (args) =>
      jsonOk(
        await readRangeNormalized(
          args.range,
          { document_id: args.document_id, sheet: args.sheet, table: args.table },
          args.include_formulas,
          args.include_formatted,
        ),
      ),
  );

  register(
    "numbers_write_cell",
    {
      title: "Write a cell",
      description:
        "Writes one cell and returns the new raw/formatted value and formula plus the previous value and formula. Strings are stored as literal text even if they start with '=' or look numeric; use {formula:\"=...\"} for formulas. null clears the cell. If Numbers rejects a formula, the cell is restored and FORMULA_NOT_APPLIED is returned. Does not expand the table beyond its current bounds.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        cell: z.string().trim().min(1).describe("Cell in A1 notation, e.g. \"B2\"."),
        value: cellValueSchema,
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) => {
      const cell = parseCellRef(args.cell);
      const token = encodeCellInput(args.value as CellInput);
      if (Buffer.byteLength(token, "utf8") > config.maxArgBytes) {
        throw new ToolError(
          "VALUE_TOO_LARGE",
          `Cell value exceeds the maximum argument size of ${config.maxArgBytes} bytes.`,
          { details: { max_arg_bytes: config.maxArgBytes } },
        );
      }
      return jsonOk(
        await runProgram(
          "write_cell",
          AS.writeCellProgram(
            args.document_id ?? "",
            args.sheet ?? "",
            args.table ?? "",
            cell.cell,
            cell.row,
            cell.column,
            token,
          ),
        ),
      );
    },
  );

  register(
    "numbers_write_range",
    {
      title: "Write a block of cells",
      description:
        `Writes a rectangular 2D array of values starting at start_cell in one optimized AppleScript call (much faster than repeated single-cell writes). values[0][0] goes to start_cell; every row must have the same non-empty length. Cell semantics match numbers_write_cell: strings are literal text, numbers numeric, booleans real where possible, null clears, {formula:\"=...\"} sets a formula. The whole target range must fit inside the current table. Maximum ${config.maxCells} cells and ${config.maxArgBytes} bytes of value arguments per call. Formula cells are verified first; if Numbers rejects any formula, all formula cells changed by the call are restored and FORMULA_NOT_APPLIED is returned before plain values are written. Returns computed values as a 2D matrix.`,
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        start_cell: z.string().trim().min(1).describe("Top-left cell in A1 notation, e.g. \"B2\"."),
        values: z
          .array(z.array(cellValueSchema).min(1))
          .min(1)
          .describe("Row-major 2D array; all rows must have equal length."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) => {
      const first = args.values[0];
      if (!first || first.length === 0) {
        throw new ToolError("INVALID_VALUES", "values must contain at least one row and one column.");
      }
      const width = first.length;
      if (args.values.some((row) => row.length !== width)) {
        throw new ToolError("INVALID_VALUES", "All rows in values must have the same length.");
      }
      const rows = args.values.length;
      const columns = width;
      const cellCount = rows * columns;
      if (cellCount > config.maxCells) {
        throw new ToolError(
          "RANGE_TOO_LARGE",
          `Write contains ${cellCount} cells; the current limit is ${config.maxCells}. Split it into smaller blocks.`,
          { details: { cells: cellCount, max_cells: config.maxCells } },
        );
      }
      const start = parseCellRef(args.start_cell);
      const parsed = rangeFromStart(start.cell, rows, columns);
      const tokens = flatten(args.values).map((value) => encodeCellInput(value as CellInput));
      const totalBytes = tokens.reduce((sum, token) => sum + Buffer.byteLength(token, "utf8") + 1, 0);
      if (totalBytes > config.maxArgBytes) {
        throw new ToolError(
          "VALUE_TOO_LARGE",
          `Write arguments total ${totalBytes} bytes; the current limit is ${config.maxArgBytes}. Split the write into smaller blocks.`,
          { details: { total_bytes: totalBytes, max_arg_bytes: config.maxArgBytes } },
        );
      }

      const raw = await runProgram<{
        document_id: string;
        sheet: string;
        table: string;
        range: string;
        rows: number;
        columns: number;
        written: number;
        values: unknown[];
      }>(
        "write_range",
        AS.writeRangeProgram({
          docRef: args.document_id ?? "",
          sheetRef: args.sheet ?? "",
          tableRef: args.table ?? "",
          range: parsed.range,
          startRow: parsed.startRow,
          startColumn: parsed.startColumn,
          endRow: parsed.endRow,
          endColumn: parsed.endColumn,
          columnCount: parsed.columns,
          tokens,
        }),
      );
      return jsonOk({
        ...raw,
        values: reshape(raw.values, raw.rows, raw.columns),
      });
    },
  );

  register(
    "numbers_get_formula",
    {
      title: "Read formulas in a range",
      description:
        `Returns a 2D matrix of formula strings for a cell or rectangular A1 range; cells without a formula are null. Formula text is Numbers' canonical representation (for example multiplication may appear as ×). Maximum ${config.maxCells} cells per call.`,
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        range: rangeCellSchema,
      }),
      annotations: { readOnlyHint: true, destructiveHint: false, idempotentHint: true },
    },
    async (args) => {
      const result = await readRangeNormalized(
        args.range,
        { document_id: args.document_id, sheet: args.sheet, table: args.table },
        true,
        false,
      );
      return jsonOk({
        document_id: result.document_id,
        sheet: result.sheet,
        table: result.table,
        range: result.range,
        rows: result.rows,
        columns: result.columns,
        formulas: result.formulas,
      });
    },
  );

  register(
    "numbers_set_formula",
    {
      title: "Set a formula in one cell",
      description:
        "Sets a formula (must start with '=') in one cell and returns the canonical formula, computed value and formatted value. Uses the Mac's regional formula syntax (commonly ';' between function arguments when the decimal separator is ','). If Numbers rejects the formula, the cell is restored to its previous value/formula and FORMULA_NOT_APPLIED is returned.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        cell: z.string().trim().min(1).describe("Target cell in A1 notation."),
        formula: z.string().min(2).max(16384).describe("Formula starting with '=', e.g. \"=SUM(B2:B10)\"."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) => {
      const cell = parseCellRef(args.cell);
      const formula = validateFormula(args.formula);
      if (Buffer.byteLength(formula, "utf8") > config.maxArgBytes) {
        throw new ToolError("VALUE_TOO_LARGE", `Formula exceeds ${config.maxArgBytes} bytes.`);
      }
      return jsonOk(
        await runProgram(
          "set_formula",
          AS.setFormulaProgram(
            args.document_id ?? "",
            args.sheet ?? "",
            args.table ?? "",
            cell.cell,
            cell.row,
            cell.column,
            formula,
          ),
        ),
      );
    },
  );

  // -------------------------------------------------------------------------
  // Formatting
  // -------------------------------------------------------------------------

  register(
    "numbers_format_range",
    {
      title: "Format cells in a range",
      description:
        "Formats a rectangular A1 range in one call. Only provided properties are changed: font_name (an installed font such as \"Helvetica Neue\"), font_size (1..4096), format (automatic, number, currency, percent, date and time, fraction, scientific, text, duration, rating, checkbox, pop up menu, slider, stepper, numeral system), alignment (auto align, left, center, right, justify), vertical_alignment (top, center, bottom), text_color/background_color (#RRGGBB), text_wrap. Numbers may ignore a number format that is incompatible with a cell's data type, and color readback can be color-managed. To verify the visual result, call numbers_read_cell/range with include_formatted=true.",
      inputSchema: z
        .object({
          document_id: documentRefSchema,
          sheet: sheetRefSchema,
          table: tableRefSchema,
          range: rangeCellSchema,
          font_name: z
            .string()
            .trim()
            .min(1)
            .max(128)
            .refine(noControlCharacters, "Font name must not contain control characters.")
            .optional(),
          font_size: z.number().min(1).max(4096).optional(),
          format: z.enum(FORMATS).optional(),
          alignment: z.enum(HORIZONTAL_ALIGNMENTS).optional(),
          vertical_alignment: z.enum(VERTICAL_ALIGNMENTS).optional(),
          text_color: z.string().trim().regex(/^#?[0-9a-fA-F]{6}$/, "Use a hex color such as #1A2B3C.").optional(),
          background_color: z
            .string()
            .trim()
            .regex(/^#?[0-9a-fA-F]{6}$/, "Use a hex color such as #1A2B3C.")
            .optional(),
          text_wrap: z.boolean().optional(),
        })
        .refine(
          (value) =>
            value.font_name !== undefined ||
            value.font_size !== undefined ||
            value.format !== undefined ||
            value.alignment !== undefined ||
            value.vertical_alignment !== undefined ||
            value.text_color !== undefined ||
            value.background_color !== undefined ||
            value.text_wrap !== undefined,
          { message: "Provide at least one formatting property." },
        ),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true },
    },
    async (args) => {
      const parsed = parseRangeRef(args.range);
      if (parsed.cellCount > config.maxCells) {
        throw new ToolError(
          "RANGE_TOO_LARGE",
          `Range ${parsed.range} contains ${parsed.cellCount} cells; the current limit is ${config.maxCells}.`,
        );
      }
      const textColor = args.text_color ? normalizeHexColor(args.text_color) : undefined;
      const backgroundColor = args.background_color ? normalizeHexColor(args.background_color) : undefined;
      const raw = await runProgram<Record<string, unknown>>(
        "format_range",
        AS.formatRangeProgram({
          docRef: args.document_id ?? "",
          sheetRef: args.sheet ?? "",
          tableRef: args.table ?? "",
          range: parsed.range,
          startRow: parsed.startRow,
          startColumn: parsed.startColumn,
          endRow: parsed.endRow,
          endColumn: parsed.endColumn,
          ...(args.font_name === undefined ? {} : { fontName: args.font_name }),
          ...(args.font_size === undefined ? {} : { fontSize: args.font_size }),
          ...(args.format === undefined ? {} : { format: args.format }),
          ...(args.alignment === undefined ? {} : { alignment: args.alignment }),
          ...(args.vertical_alignment === undefined ? {} : { verticalAlignment: args.vertical_alignment }),
          ...(textColor === undefined ? {} : { textColor }),
          ...(backgroundColor === undefined ? {} : { backgroundColor }),
          ...(args.text_wrap === undefined ? {} : { textWrap: args.text_wrap }),
        }),
      );
      const applied: Record<string, unknown> = {};
      if (args.font_name !== undefined) applied.font_name = args.font_name;
      if (args.font_size !== undefined) applied.font_size = args.font_size;
      if (args.format !== undefined) applied.format = args.format;
      if (args.alignment !== undefined) applied.alignment = args.alignment;
      if (args.vertical_alignment !== undefined) applied.vertical_alignment = args.vertical_alignment;
      if (textColor !== undefined) applied.text_color = textColor;
      if (backgroundColor !== undefined) applied.background_color = backgroundColor;
      if (args.text_wrap !== undefined) applied.text_wrap = args.text_wrap;
      const { applied: _rawApplied, ...rest } = raw;
      return jsonOk({ ...rest, applied });
    },
  );

  // -------------------------------------------------------------------------
  // Rows and columns
  // -------------------------------------------------------------------------

  register(
    "numbers_add_rows",
    {
      title: "Add rows to a table",
      description:
        "Adds count empty rows. Without at_row, appends rows to the data area at the end (fast; count up to 10000). With at_row, inserts relative to that row using where=above|below (default below; count up to 250 per call, repeat for larger inserts). Inserting relative to header/footer rows follows Numbers behavior and can change header_row_count/footer_row_count. Returns updated table metadata.",
      inputSchema: z
        .object({
          document_id: documentRefSchema,
          sheet: sheetRefSchema,
          table: tableRefSchema,
          count: z.number().int().min(1).max(COUNT_LIMIT_APPEND_ROWS).describe("Number of rows to add."),
          at_row: z.number().int().min(1).max(MAX_ROW).optional().describe("Reference row (1-based). Omit to append at the end."),
          where: z
            .enum(["above", "below"])
            .optional()
            .describe("Insert above or below at_row. Default below. Only valid together with at_row."),
        })
        .refine((value) => value.at_row !== undefined || value.where === undefined, {
          message: "where requires at_row. Omit both to append rows.",
        }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    },
    async (args) => {
      if (args.at_row !== undefined && args.count > COUNT_LIMIT_RELATIVE) {
        throw new ToolError(
          "LIMIT_EXCEEDED",
          `Inserting relative to at_row is limited to ${COUNT_LIMIT_RELATIVE} rows per call. Repeat the call or omit at_row to append larger blocks.`,
        );
      }
      return jsonOk(
        await runProgram(
          "add_rows",
          AS.addRowsProgram(
            args.document_id ?? "",
            args.sheet ?? "",
            args.table ?? "",
            args.count,
            args.at_row ?? null,
            args.where ?? "below",
          ),
        ),
      );
    },
  );

  register(
    "numbers_add_columns",
    {
      title: "Add columns to a table",
      description:
        "Adds count empty columns. Without at_column, appends columns at the right (fast; count up to 1000). With at_column, inserts relative to that column using where=before|after (default after; count up to 250 per call). Inserting next to header columns follows Numbers behavior and can change header_column_count. Returns updated table metadata.",
      inputSchema: z
        .object({
          document_id: documentRefSchema,
          sheet: sheetRefSchema,
          table: tableRefSchema,
          count: z.number().int().min(1).max(COUNT_LIMIT_APPEND_COLUMNS).describe("Number of columns to add."),
          at_column: z
            .number()
            .int()
            .min(1)
            .max(MAX_COLUMN)
            .optional()
            .describe("Reference column (1-based). Omit to append at the right."),
          where: z
            .enum(["before", "after"])
            .optional()
            .describe("Insert before or after at_column. Default after. Only valid together with at_column."),
        })
        .refine((value) => value.at_column !== undefined || value.where === undefined, {
          message: "where requires at_column. Omit both to append columns.",
        }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    },
    async (args) => {
      if (args.at_column !== undefined && args.count > COUNT_LIMIT_RELATIVE) {
        throw new ToolError(
          "LIMIT_EXCEEDED",
          `Inserting relative to at_column is limited to ${COUNT_LIMIT_RELATIVE} columns per call. Repeat the call or omit at_column to append larger blocks.`,
        );
      }
      return jsonOk(
        await runProgram(
          "add_columns",
          AS.addColumnsProgram(
            args.document_id ?? "",
            args.sheet ?? "",
            args.table ?? "",
            args.count,
            args.at_column ?? null,
            args.where ?? "after",
          ),
        ),
      );
    },
  );

  register(
    "numbers_remove_rows",
    {
      title: "Remove rows from a table (destructive)",
      description:
        `PERMANENTLY removes count rows starting at start_row (1-based), including any values and formatting in those rows. Up to ${COUNT_LIMIT_RELATIVE} rows per call; at least one row must remain. Requires confirmation: the first call without confirm_token returns a preview plus confirmation_required (or asks via MCP elicitation) and removes nothing; repeat the identical call with confirm_token after user approval.`,
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        start_row: z.number().int().min(1).max(MAX_ROW).describe("First row to remove (1-based)."),
        count: z.number().int().min(1).max(COUNT_LIMIT_RELATIVE).describe("Number of rows to remove."),
        confirm_token: confirmTokenSchema,
      }),
      annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: false },
    },
    async (args) => {
      const structure = await getStructure(args.document_id);
      const sheet = matchSheet(structure, args.sheet);
      const table = matchTable(sheet, args.table);
      const endRow = args.start_row + args.count - 1;
      if (args.start_row < 1 || endRow > table.row_count) {
        throw new ToolError(
          "ROW_OUT_OF_BOUNDS",
          `Cannot remove rows ${args.start_row}..${endRow} from table "${table.name}" with ${table.row_count} rows.`,
          { details: { row_count: table.row_count } },
        );
      }
      if (table.row_count - args.count < 1) {
        throw new ToolError("LAST_ROW", "Cannot remove all rows from a table. At least one row must remain.");
      }
      const gate = await confirmationGate(
        "numbers_remove_rows",
        args as Record<string, unknown>,
        {
          action: "remove_rows",
          document: documentPreview(structure),
          sheet: sheet.name,
          table: table.name,
          start_row: args.start_row,
          count: args.count,
          end_row: endRow,
          current_row_count: table.row_count,
          resulting_row_count: table.row_count - args.count,
          warning: "Cells in the removed rows will be permanently deleted.",
        },
        `Permanently remove ${args.count} row(s) (${args.start_row}..${endRow}) from table "${table.name}" on sheet "${sheet.name}"?`,
      );
      if (gate) return gate;
      return jsonOk(
        await runProgram(
          "remove_rows",
          AS.removeRowsProgram(structure.id, sheet.name, table.name, args.start_row, args.count),
        ),
      );
    },
  );

  register(
    "numbers_remove_columns",
    {
      title: "Remove columns from a table (destructive)",
      description:
        `PERMANENTLY removes count columns starting at start_column (1-based), including any values and formatting in those columns. Up to ${COUNT_LIMIT_RELATIVE} columns per call; at least one column must remain. Requires confirmation: the first call without confirm_token returns a preview plus confirmation_required (or asks via MCP elicitation) and removes nothing; repeat the identical call with confirm_token after user approval.`,
      inputSchema: z.object({
        document_id: documentRefSchema,
        sheet: sheetRefSchema,
        table: tableRefSchema,
        start_column: z.number().int().min(1).max(MAX_COLUMN).describe("First column to remove (1-based)."),
        count: z.number().int().min(1).max(COUNT_LIMIT_RELATIVE).describe("Number of columns to remove."),
        confirm_token: confirmTokenSchema,
      }),
      annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: false },
    },
    async (args) => {
      const structure = await getStructure(args.document_id);
      const sheet = matchSheet(structure, args.sheet);
      const table = matchTable(sheet, args.table);
      const endColumn = args.start_column + args.count - 1;
      if (args.start_column < 1 || endColumn > table.column_count) {
        throw new ToolError(
          "COLUMN_OUT_OF_BOUNDS",
          `Cannot remove columns ${args.start_column}..${endColumn} from table "${table.name}" with ${table.column_count} columns.`,
          { details: { column_count: table.column_count } },
        );
      }
      if (table.column_count - args.count < 1) {
        throw new ToolError("LAST_COLUMN", "Cannot remove all columns from a table. At least one column must remain.");
      }
      const gate = await confirmationGate(
        "numbers_remove_columns",
        args as Record<string, unknown>,
        {
          action: "remove_columns",
          document: documentPreview(structure),
          sheet: sheet.name,
          table: table.name,
          start_column: args.start_column,
          count: args.count,
          end_column: endColumn,
          current_column_count: table.column_count,
          resulting_column_count: table.column_count - args.count,
          warning: "Cells in the removed columns will be permanently deleted.",
        },
        `Permanently remove ${args.count} column(s) (${args.start_column}..${endColumn}) from table "${table.name}" on sheet "${sheet.name}"?`,
      );
      if (gate) return gate;
      return jsonOk(
        await runProgram(
          "remove_columns",
          AS.removeColumnsProgram(structure.id, sheet.name, table.name, args.start_column, args.count),
        ),
      );
    },
  );

  // -------------------------------------------------------------------------
  // Import / export
  // -------------------------------------------------------------------------

  register(
    "numbers_export_document",
    {
      title: "Export a document to CSV or XLSX",
      description:
        "Exports the whole open document. xlsx: one Excel workbook file (Numbers may add an \"Export Summary\" worksheet). csv: if the document has a single table, one physical CSV file; if it has multiple sheets/tables, a DIRECTORY at path containing one CSV per sheet/table. CSV delimiters and number formatting follow this Mac's regional settings. path must be inside the allowed directories and have .csv or .xlsx extension. If path already exists, it is replaced only after successful export and only after confirmation (preview + confirm_token, or MCP elicitation); the first call without confirmation returns confirmation_required and writes nothing.",
      inputSchema: z.object({
        document_id: documentRefSchema,
        format: z.enum(["csv", "xlsx"]).describe("Export format."),
        path: z.string().trim().min(1).max(4096).describe("Destination .csv or .xlsx path inside the allowed directories."),
        confirm_token: confirmTokenSchema,
      }),
      annotations: { readOnlyHint: false, destructiveHint: true, idempotentHint: false },
    },
    async (args) => {
      const structure = await getStructure(args.document_id);
      const tablesTotal = totalTableCount(structure);
      const outputKind = describeOutputKind(args.format, tablesTotal);
      const target = pathPolicy.resolveForWrite(args.path, { extensions: [`.${args.format}`] });
      if (target.exists && target.existingKind === undefined) {
        throw new ToolError("INVALID_TARGET", `Existing target "${target.path}" is not a regular file or directory.`);
      }

      if (target.exists) {
        const gate = await confirmationGate(
          "numbers_export_document",
          args as Record<string, unknown>,
          {
            action: "export_overwrite",
            document: documentPreview(structure),
            format: args.format,
            target_path: target.path,
            existing_kind: target.existingKind,
            output_kind: outputKind,
            total_tables: tablesTotal,
            warning:
              "The existing target will be permanently replaced by the export output, but only after Numbers finishes exporting successfully.",
          },
          target.existingKind === "directory"
            ? `Replace existing directory "${target.path}" with the ${args.format.toUpperCase()} export of "${structure.name}"?`
            : `Replace existing file "${target.path}" with the ${args.format.toUpperCase()} export of "${structure.name}"?`,
        );
        if (gate) return gate;
      }

      pathPolicy.ensureParentDirectory(target.path);
      const parent = path.dirname(target.path);
      const stagingPath = path.join(
        parent,
        `.numbers-mcp-export-${process.pid}-${randomBytes(8).toString("hex")}${path.extname(target.path).toLowerCase()}`,
      );
      let backupPath: string | undefined;
      let committed = false;
      try {
        await runProgram(
          "export_document",
          AS.exportDocumentProgram(structure.id, stagingPath, args.format),
        );
        if (!fs.existsSync(stagingPath)) {
          throw new ToolError(
            "EXPORT_FAILED",
            `Numbers reported success but produced no output for "${structure.name}".`,
          );
        }

        const existedAtCommit = fs.existsSync(target.path);
        if (existedAtCommit) {
          backupPath = path.join(
            parent,
            `.numbers-mcp-backup-${process.pid}-${randomBytes(8).toString("hex")}`,
          );
          fs.renameSync(target.path, backupPath);
        }
        try {
          fs.renameSync(stagingPath, target.path);
        } catch (renameError) {
          if (backupPath && fs.existsSync(backupPath)) {
            try {
              fs.renameSync(backupPath, target.path);
              backupPath = undefined;
            } catch {
              // Keep backupPath for the error report below.
            }
          }
          throw new ToolError(
            "EXPORT_FAILED",
            `Could not move the exported output into "${target.path}": ${(renameError as Error).message}`,
          );
        }
        committed = true;
        if (backupPath) {
          fs.rmSync(backupPath, { recursive: true, force: true });
          backupPath = undefined;
        }

        const { kind, files } = collectOutputFiles(target.path);
        const notes =
          args.format === "csv"
            ? [
                kind === "directory"
                  ? "CSV export produced a directory containing one CSV file per sheet/table."
                  : "CSV export produced one physical file for the document's single table.",
                "CSV delimiters and decimal formatting follow this Mac's regional settings.",
              ]
            : ["Microsoft Excel export may include an extra \"Export Summary\" worksheet."];
        return jsonOk({
          document_id: structure.id,
          document_name: structure.name,
          format: args.format,
          path: target.path,
          kind,
          replaced_existing: existedAtCommit,
          total_tables: tablesTotal,
          files,
          notes,
        });
      } catch (error) {
        if (!committed) {
          try {
            if (fs.existsSync(stagingPath)) fs.rmSync(stagingPath, { recursive: true, force: true });
          } catch {
            // Best-effort cleanup only; preserve the original error.
          }
          if (backupPath && fs.existsSync(backupPath) && !fs.existsSync(target.path)) {
            try {
              fs.renameSync(backupPath, target.path);
            } catch {
              // Original error is more useful; backup remains next to target.
            }
          }
        }
        throw error;
      }
    },
  );

  register(
    "numbers_import_spreadsheet",
    {
      title: "Import CSV or XLSX as a new document",
      description:
        "Imports a .csv or .xlsx file from the allowed directories by opening it in Numbers. Numbers creates a NEW, initially unsaved Numbers document with the imported data (source file is not modified). Use numbers_save_document(path=...) afterwards to store it as a native .numbers file. Returns the source path, detected format, and the full structure of the new document. CSV type inference (numbers/booleans/headers) is performed by Numbers.",
      inputSchema: z.object({
        path: z.string().trim().min(1).max(4096).describe("Existing .csv or .xlsx file inside the allowed directories."),
      }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: false },
    },
    async (args) => {
      const resolved = pathPolicy.resolveForRead(args.path, {
        expectKind: "file",
        extensions: [".csv", ".xlsx"],
      });
      const beforeDocs = await listDocuments();
      const beforeIds = new Set(beforeDocs.map((doc) => doc.id));
      await opener.open(resolved.path);

      // LaunchServices returns as soon as the file is handed to Numbers; importing
      // happens asynchronously. While Numbers finalizes the new document its ID can
      // briefly be unresolvable, so retry structure reads until the deadline.
      const deadline = Date.now() + Math.min(Math.max(config.timeoutMs, 5_000), 120_000);
      let structure: DocumentStructure | undefined;
      while (structure === undefined) {
        const docs = await listDocuments();
        const candidates = docs.filter((doc) => !beforeIds.has(doc.id));
        for (const candidate of candidates) {
          try {
            structure = await getStructure(candidate.id);
            break;
          } catch (error) {
            if (isToolError(error) && error.code === "DOCUMENT_NOT_FOUND") continue;
            throw error;
          }
        }
        if (structure !== undefined) break;
        if (Date.now() >= deadline) {
          throw new ToolError(
            "IMPORT_NO_NEW_DOCUMENT",
            `Numbers did not finish importing "${resolved.path}" into a new document. The file may be unsupported, damaged, or Numbers may be waiting on an alert.`,
            {
              details: { source_path: resolved.path },
              hint: "Check Numbers for an alert, then verify the file opens in Numbers manually and retry.",
            },
          );
        }
        await delay(200);
      }

      return jsonOk({
        source_path: resolved.path,
        format: resolved.path.toLowerCase().endsWith(".csv") ? "csv" : "xlsx",
        document: structure,
        note: "Imported into a new unsaved Numbers document. Call numbers_save_document with a .numbers path to keep it.",
      });
    },
  );

  return { mcpServer, config, runner, pathPolicy, confirmations, opener };
}
