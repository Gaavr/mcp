import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { InMemoryTransport } from "@modelcontextprotocol/sdk/inMemory.js";
import { ElicitRequestSchema, type ElicitResult } from "@modelcontextprotocol/sdk/types.js";
import type { AppleScriptRequest, AppleScriptRunner } from "../src/runner.js";
import { createNumbersServer, type NumbersServerHandle } from "../src/server.js";
import { loadConfig } from "../src/config.js";
import { ToolError } from "../src/errors.js";
import type { SpreadsheetOpener } from "../src/launcher.js";
import type {
  DocumentStructure,
  DocumentSummary,
  ListDocumentsResult,
  SheetStructure,
  TableMeta,
} from "../src/types.js";

// ---------------------------------------------------------------------------
// Test harness
// ---------------------------------------------------------------------------

class FakeRunner implements AppleScriptRunner {
  readonly calls: AppleScriptRequest[] = [];
  handler: (request: AppleScriptRequest) => unknown | Promise<unknown>;

  constructor(handler: (request: AppleScriptRequest) => unknown | Promise<unknown> = () => ({})) {
    this.handler = handler;
  }

  async run<T = unknown>(request: AppleScriptRequest): Promise<T> {
    this.calls.push({ ...request, args: [...request.args] });
    return (await this.handler(request)) as T;
  }

  operations(): string[] {
    return this.calls.map((call) => call.operation);
  }

  callsFor(operation: string): AppleScriptRequest[] {
    return this.calls.filter((call) => call.operation === operation);
  }
}

interface CallOutcome {
  isError: boolean;
  text: string;
  data: any;
}

interface Harness {
  dir: string;
  fake: FakeRunner;
  handle: NumbersServerHandle;
  client: Client;
  call(name: string, args?: Record<string, unknown>): Promise<CallOutcome>;
}

function makeTempDir(t: { after(fn: () => void): void }, prefix = "numbers-mcp-test-"): string {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

async function openHarness(
  t: { after(fn: () => void | Promise<void>): void },
  options: {
    dir?: string;
    handler?: (request: AppleScriptRequest) => unknown | Promise<unknown>;
    env?: Record<string, string>;
    onElicit?: (message: string) => ElicitResult | Promise<ElicitResult>;
    opener?: SpreadsheetOpener;
  } = {},
): Promise<Harness> {
  const dir = options.dir ?? makeTempDir(t);
  const fake = new FakeRunner(options.handler ?? (() => ({})));
  const config = loadConfig({
    NUMBERS_MCP_ALLOWED_DIRS: dir,
    NUMBERS_MCP_ELICITATION: options.onElicit ? "1" : "0",
    ...options.env,
  } as NodeJS.ProcessEnv);
  const handle = createNumbersServer({
    config,
    runner: fake,
    ...(options.opener === undefined ? {} : { opener: options.opener }),
  });
  const [clientTransport, serverTransport] = InMemoryTransport.createLinkedPair();
  const capabilities = options.onElicit ? { elicitation: { form: {} } } : {};
  const client = new Client({ name: "numbers-mcp-test-client", version: "1.0.0" }, { capabilities });
  if (options.onElicit) {
    client.setRequestHandler(ElicitRequestSchema, async (request) => options.onElicit!(request.params.message));
  }
  await Promise.all([handle.mcpServer.connect(serverTransport), client.connect(clientTransport)]);
  t.after(async () => {
    try {
      await client.close();
    } catch {
      // The test may already have closed the client.
    }
  });

  return {
    dir,
    fake,
    handle,
    client,
    async call(name, args = {}) {
      const result = (await client.callTool({ name, arguments: args })) as {
        content?: Array<{ type: string; text?: string }>;
        isError?: boolean;
      };
      const textBlock = result.content?.find((block) => block.type === "text");
      const text = textBlock?.text ?? "";
      let data: any;
      try {
        data = JSON.parse(text);
      } catch {
        data = undefined;
      }
      return { isError: Boolean(result.isError), text, data };
    },
  };
}

function makeDoc(overrides: Partial<DocumentSummary> = {}): DocumentSummary {
  return {
    index: 1,
    id: "DOC-1",
    name: "Book.numbers",
    path: null,
    modified: false,
    active_sheet: "Main",
    sheet_count: 1,
    ...overrides,
  };
}

function makeTable(overrides: Partial<TableMeta> = {}): TableMeta {
  return {
    index: 1,
    name: "Table 1",
    row_count: 5,
    column_count: 4,
    header_row_count: 1,
    header_column_count: 0,
    footer_row_count: 0,
    range: "A1:D5",
    ...overrides,
  };
}

function makeSheet(name: string, tables: TableMeta[] = [makeTable()], overrides: Partial<SheetStructure> = {}): SheetStructure {
  return { index: 1, name, active: false, tables, ...overrides };
}

function makeStructure(sheets: SheetStructure[], overrides: Partial<DocumentStructure> = {}): DocumentStructure {
  return {
    ...makeDoc({ sheet_count: sheets.length }),
    sheets,
    ...overrides,
  };
}

function twoSheetStructure(): DocumentStructure {
  return makeStructure(
    [
      makeSheet("Main", [makeTable({ name: "Data", row_count: 5, column_count: 4, range: "A1:D5" })], {
        index: 1,
        active: true,
      }),
      makeSheet("Other", [], { index: 2 }),
    ],
    { sheet_count: 2 },
  );
}

function expectToolError(outcome: CallOutcome, code: string): void {
  assert.equal(outcome.isError, true, `expected error ${code}, got success: ${outcome.text}`);
  assert.equal(outcome.data?.error?.code, code, `unexpected error payload: ${outcome.text}`);
}

// ---------------------------------------------------------------------------
// Discovery and basic tools
// ---------------------------------------------------------------------------

test("server exposes the full Numbers toolset with MCP annotations", async (t) => {
  const docs = [makeDoc({ id: "D1", name: "Alpha.numbers", index: 1 }), makeDoc({ id: "D2", name: "Beta", index: 2 })];
  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation === "list_documents") return { documents: docs } satisfies ListDocumentsResult;
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const listed = await h.client.listTools();
  const names = listed.tools.map((tool) => tool.name);
  assert.equal(names.length, 26);
  for (const expected of [
    "numbers_list_documents",
    "numbers_get_document_structure",
    "numbers_create_document",
    "numbers_open_document",
    "numbers_save_document",
    "numbers_close_document",
    "numbers_create_sheet",
    "numbers_create_table",
    "numbers_rename_sheet",
    "numbers_delete_sheet",
    "numbers_set_active_sheet",
    "numbers_rename_table",
    "numbers_update_table",
    "numbers_read_cell",
    "numbers_read_range",
    "numbers_write_cell",
    "numbers_write_range",
    "numbers_get_formula",
    "numbers_set_formula",
    "numbers_format_range",
    "numbers_add_rows",
    "numbers_add_columns",
    "numbers_remove_rows",
    "numbers_remove_columns",
    "numbers_export_document",
    "numbers_import_spreadsheet",
  ]) {
    assert.ok(names.includes(expected), `missing tool ${expected}`);
  }

  const byName = new Map(listed.tools.map((tool) => [tool.name, tool]));
  assert.equal(byName.get("numbers_list_documents")?.annotations?.readOnlyHint, true);
  assert.equal(byName.get("numbers_read_range")?.annotations?.readOnlyHint, true);
  assert.equal(byName.get("numbers_write_range")?.annotations?.readOnlyHint, false);
  assert.equal(byName.get("numbers_delete_sheet")?.annotations?.destructiveHint, true);
  assert.equal(byName.get("numbers_remove_rows")?.annotations?.destructiveHint, true);
  assert.ok(byName.get("numbers_delete_sheet")?.inputSchema.properties?.confirm_token);
  assert.ok(byName.get("numbers_write_range")?.inputSchema.properties?.values);
  for (const tool of listed.tools) {
    assert.ok((tool.description ?? "").length > 20, `${tool.name} should have a useful description`);
    assert.equal((tool.inputSchema as { type?: string }).type, "object");
  }

  const listedDocs = await h.call("numbers_list_documents");
  assert.equal(listedDocs.isError, false);
  assert.deepEqual(listedDocs.data.documents.map((doc: DocumentSummary) => doc.id), ["D1", "D2"]);
  assert.deepEqual(h.fake.calls.map((call) => call.operation), ["list_documents"]);
});

test("numbers_create_document appends .numbers, creates parent dirs, and refuses existing or outside paths", async (t) => {
  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation !== "create_document") throw new Error(`unexpected operation ${request.operation}`);
      const target = request.args[1]!;
      return {
        saved_to: target,
        document: makeDoc({ id: "NEW-DOC", name: path.basename(target), path: target }),
      };
    },
  });

  const target = path.join(h.dir, "nested", "deep", "budget");
  const created = await h.call("numbers_create_document", { template: "Blank", path: target });
  assert.equal(created.isError, false);
  assert.equal(created.data.saved_to, `${target}.numbers`);
  assert.equal(fs.statSync(path.dirname(`${target}.numbers`)).isDirectory(), true);
  const firstCall = h.fake.callsFor("create_document")[0]!;
  assert.equal(firstCall.args[0], "Blank");
  assert.equal(firstCall.args[1], `${target}.numbers`);

  const existing = path.join(h.dir, "exists.numbers");
  fs.writeFileSync(existing, "do not overwrite");
  const countBefore = h.fake.calls.length;
  const refused = await h.call("numbers_create_document", { path: existing });
  expectToolError(refused, "FILE_EXISTS");
  assert.equal(fs.readFileSync(existing, "utf8"), "do not overwrite");
  assert.equal(h.fake.calls.length, countBefore, "existing target must be rejected before touching Numbers");

  const outside = path.join(h.dir, "..", "escape.numbers");
  expectToolError(await h.call("numbers_create_document", { path: outside }), "PATH_NOT_ALLOWED");
  expectToolError(await h.call("numbers_create_document", { path: path.join(h.dir, "wrong.txt") }), "INVALID_EXTENSION");
});

test("numbers_read_range validates limits, maps A1 bounds to AppleScript, and reshapes matrices", async (t) => {
  const h = await openHarness(t, {
    env: { NUMBERS_MCP_MAX_CELLS: "4" },
    handler: (request) => {
      if (request.operation !== "read_range") throw new Error(`unexpected operation ${request.operation}`);
      return {
        document_id: "D",
        sheet: "Data",
        table: "Sales",
        range: request.args[3],
        rows: 2,
        columns: 2,
        values: [1, 2, 3, 4],
        formulas: request.args[8] === "1" ? [null, "=A1×2", null, null] : null,
        formatted_values: request.args[9] === "1" ? ["1", "2", "3", "4"] : null,
      };
    },
  });

  const read = await h.call("numbers_read_range", {
    document_id: "DOC-1",
    sheet: "Data",
    table: "Sales",
    range: "b2:c3",
    include_formulas: true,
    include_formatted: true,
  });
  assert.equal(read.isError, false);
  assert.deepEqual(read.data.values, [
    [1, 2],
    [3, 4],
  ]);
  assert.deepEqual(read.data.formulas, [
    [null, "=A1×2"],
    [null, null],
  ]);
  assert.deepEqual(read.data.formatted_values, [
    ["1", "2"],
    ["3", "4"],
  ]);
  assert.equal(read.data.range, "B2:C3");
  assert.deepEqual(h.fake.calls[0]!.args, [
    "DOC-1",
    "Data",
    "Sales",
    "B2:C3",
    "2",
    "2",
    "3",
    "3",
    "1",
    "1",
  ]);

  const defaults = await h.call("numbers_read_range", { range: "A1:B2" });
  assert.equal(defaults.isError, false);
  assert.equal(defaults.data.formulas, null);
  assert.equal(defaults.data.formatted_values, null);
  assert.deepEqual(h.fake.calls[1]!.args.slice(0, 4), ["", "", "", "A1:B2"]);
  assert.deepEqual(h.fake.calls[1]!.args.slice(8), ["0", "0"]);

  const callsBefore = h.fake.calls.length;
  expectToolError(await h.call("numbers_read_range", { range: "A1:C2" }), "RANGE_TOO_LARGE");
  expectToolError(await h.call("numbers_read_range", { range: "A1:B2:C3" }), "INVALID_RANGE");
  expectToolError(await h.call("numbers_read_range", { range: "A0:B2" }), "INVALID_CELL_REFERENCE");
  assert.equal(h.fake.calls.length, callsBefore, "invalid/oversized reads must not call Numbers");
});

test("numbers_write_range encodes typed tokens in row-major order and validates shape and limits", async (t) => {
  const h = await openHarness(t, {
    env: { NUMBERS_MCP_MAX_CELLS: "8" },
    handler: (request) => {
      if (request.operation !== "write_range") throw new Error(`unexpected operation ${request.operation}`);
      const rows = 2;
      const columns = 4;
      return {
        document_id: "D",
        sheet: "S",
        table: "T",
        range: request.args[3],
        rows,
        columns,
        written: rows * columns,
        values: [1, 2, 3, 4, 5, 6, 7, 8],
      };
    },
  });

  const values = [
    ["=1+1", -1, true, null],
    [{ formula: "=1+1" }, { text: "=2+2" }, 5, false],
  ];
  const written = await h.call("numbers_write_range", {
    document_id: "D",
    sheet: "S",
    table: "T",
    start_cell: "a1",
    values,
  });
  assert.equal(written.isError, false);
  assert.deepEqual(written.data.values, [
    [1, 2, 3, 4],
    [5, 6, 7, 8],
  ]);
  assert.equal(written.data.range, "A1:D2");
  assert.equal(written.data.written, 8);
  const call = h.fake.calls[0]!;
  assert.deepEqual(call.args.slice(0, 8), ["D", "S", "T", "A1:D2", "1", "1", "2", "4"]);
  assert.deepEqual(call.args.slice(8), ["T=1+1", "N-1", "Btrue", "M", "F=1+1", "T=2+2", "N5", "Bfalse"]);

  const before = h.fake.calls.length;
  const ragged = await h.call("numbers_write_range", { start_cell: "A1", values: [[1, 2], [3]] });
  assert.equal(ragged.isError, true);
  expectToolError(ragged, "INVALID_VALUES");
  expectToolError(
    await h.call("numbers_write_range", { start_cell: "A1", values: [[{ formula: "=SUM(" }]] }),
    "INVALID_FORMULA",
  );
  expectToolError(
    await h.call("numbers_write_range", { start_cell: "A1", values: [[1, 2, 3], [4, 5, 6], [7, 8, 9]] }),
    "RANGE_TOO_LARGE",
  );
  assert.equal(h.fake.calls.length, before, "invalid writes must not reach Numbers");
});

test("numbers_write_cell and numbers_read_cell normalize references and keep literal text separate from formulas", async (t) => {
  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation === "write_cell") {
        return { document_id: "D", sheet: "S", table: "T", cell: request.args[3], value: "ok", formula: null };
      }
      if (request.operation === "read_cell") {
        return { document_id: "D", sheet: "S", table: "T", cell: request.args[3], value: 42, formula: null };
      }
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const literal = await h.call("numbers_write_cell", { document_id: "D", sheet: "S", table: "T", cell: "b2", value: "=1+1" });
  assert.equal(literal.isError, false);
  assert.equal(literal.data.cell, "B2");
  assert.deepEqual(h.fake.calls[0]!.args.slice(3), ["B2", "2", "2", "T=1+1"]);

  const formula = await h.call("numbers_write_cell", { cell: "B2", value: { formula: " =SUM(A1;A2) " } });
  assert.equal(formula.isError, false);
  assert.deepEqual(h.fake.calls[1]!.args.slice(3), ["B2", "2", "2", "F=SUM(A1;A2)"]);

  const read = await h.call("numbers_read_cell", { cell: "aa10" });
  assert.equal(read.isError, false);
  assert.deepEqual(h.fake.calls[2]!.args.slice(3), ["AA10", "10", "27"]);

  const before = h.fake.calls.length;
  expectToolError(await h.call("numbers_read_cell", { cell: "A0" }), "INVALID_CELL_REFERENCE");
  // Unknown object shapes are rejected by the MCP SDK's input-schema validation.
  const invalidObject = await h.call("numbers_write_cell", { cell: "A1", value: { foo: "bar" } });
  assert.equal(invalidObject.isError, true);
  assert.equal(h.fake.calls.length, before);
});

// ---------------------------------------------------------------------------
// Destructive confirmations
// ---------------------------------------------------------------------------

test("destructive tools return a preview token, bind it to exact args, and allow one execution", async (t) => {
  const structure = twoSheetStructure();
  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation === "get_document_structure") return structuredClone(structure);
      if (request.operation === "delete_sheet") {
        return { document_id: "DOC-1", deleted_sheet: { index: 2, name: "Other" }, remaining_sheets: ["Main"] };
      }
      if (request.operation === "remove_rows") return { document_id: "DOC-1", removed_rows: { start: 4, count: 2 } };
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const first = await h.call("numbers_delete_sheet", { sheet: "Other" });
  assert.equal(first.isError, false);
  assert.equal(first.data.status, "confirmation_required");
  assert.match(first.data.confirmation_token, /^numconf_/);
  assert.equal(first.data.preview.action, "delete_sheet");
  assert.equal(first.data.preview.sheet.name, "Other");
  assert.deepEqual(h.fake.operations(), ["get_document_structure"], "first call must not delete anything");

  const badToken = await h.call("numbers_delete_sheet", {
    sheet: "Other",
    confirm_token: "numconf_definitely-not-issued",
  });
  expectToolError(badToken, "CONFIRMATION_INVALID");
  assert.equal(h.fake.callsFor("delete_sheet").length, 0);

  const changedArgs = await h.call("numbers_delete_sheet", {
    sheet: "Main",
    confirm_token: first.data.confirmation_token,
  });
  expectToolError(changedArgs, "CONFIRMATION_INVALID");
  assert.equal(changedArgs.data.error.details.reason, "mismatch");
  assert.equal(h.fake.callsFor("delete_sheet").length, 0);

  const confirmed = await h.call("numbers_delete_sheet", {
    sheet: "Other",
    confirm_token: first.data.confirmation_token,
  });
  assert.equal(confirmed.isError, false);
  assert.equal(confirmed.data.deleted_sheet.name, "Other");
  assert.equal(h.fake.callsFor("delete_sheet").length, 1);
  assert.deepEqual(h.fake.callsFor("delete_sheet")[0]!.args, ["DOC-1", "Other"]);

  const reused = await h.call("numbers_delete_sheet", {
    sheet: "Other",
    confirm_token: first.data.confirmation_token,
  });
  expectToolError(reused, "CONFIRMATION_INVALID");
  assert.equal(reused.data.error.details.reason, "used");
  assert.equal(h.fake.callsFor("delete_sheet").length, 1);

  // Range validation happens before asking for confirmation.
  expectToolError(
    await h.call("numbers_remove_rows", { sheet: "Main", table: "Data", start_row: 5, count: 2 }),
    "ROW_OUT_OF_BOUNDS",
  );
  expectToolError(
    await h.call("numbers_remove_rows", { sheet: "Main", table: "Data", start_row: 1, count: 5 }),
    "LAST_ROW",
  );
  assert.equal(h.fake.callsFor("remove_rows").length, 0);
  const rowsPreview = await h.call("numbers_remove_rows", {
    sheet: "Main",
    table: "Data",
    start_row: 4,
    count: 2,
  });
  assert.equal(rowsPreview.data.status, "confirmation_required");
  assert.equal(rowsPreview.data.preview.start_row, 4);
  assert.equal(rowsPreview.data.preview.end_row, 5);
  assert.equal(rowsPreview.data.preview.resulting_row_count, 3);
  assert.equal(h.fake.callsFor("remove_rows").length, 0, "preview must not remove rows");

  // A token for remove_rows cannot be replayed against delete_sheet.
  const crossTool = await h.call("numbers_delete_sheet", {
    sheet: "Other",
    confirm_token: rowsPreview.data.confirmation_token,
  });
  expectToolError(crossTool, "CONFIRMATION_INVALID");
});

test("destructive tools use MCP elicitation when supported and fall back to tokens otherwise", async (t) => {
  const structure = twoSheetStructure();
  const prompts: string[] = [];
  let action: "accept" | "decline" | "cancel" = "accept";

  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation === "get_document_structure") return structuredClone(structure);
      if (request.operation === "delete_sheet") return { document_id: "DOC-1", deleted_sheet: { name: "Other" } };
      throw new Error(`unexpected operation ${request.operation}`);
    },
    onElicit: (message) => {
      prompts.push(message);
      return { action, content: {} };
    },
  });

  const accepted = await h.call("numbers_delete_sheet", { sheet: "Other" });
  assert.equal(accepted.isError, false);
  assert.equal(accepted.data.deleted_sheet.name, "Other");
  assert.equal(prompts.length, 1);
  assert.match(prompts[0]!, /Permanently delete sheet "Other"/);
  assert.match(prompts[0]!, /"action": "delete_sheet"/);
  assert.deepEqual(h.fake.operations(), ["get_document_structure", "delete_sheet"]);

  action = "decline";
  const declined = await h.call("numbers_delete_sheet", { sheet: "Other" });
  assert.equal(declined.isError, false);
  assert.equal(declined.data.status, "cancelled");
  assert.equal(declined.data.action, "decline");
  assert.equal(h.fake.callsFor("delete_sheet").length, 1, "declined operation must not execute");
  assert.equal(prompts.length, 2);

  // A client without elicitation gets the token flow instead.
  const fallback = await openHarness(t, {
    handler: (request) => {
      if (request.operation === "get_document_structure") return structuredClone(structure);
      if (request.operation === "delete_sheet") return { document_id: "DOC-1", deleted_sheet: { name: "Other" } };
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });
  const pending = await fallback.call("numbers_delete_sheet", { sheet: "Other" });
  assert.equal(pending.data.status, "confirmation_required");
  assert.match(pending.data.confirmation_token, /^numconf_/);
  assert.deepEqual(fallback.fake.operations(), ["get_document_structure"]);
});

test("numbers_update_table requires confirmation only when shrinking and validates layout before prompting", async (t) => {
  const structure = twoSheetStructure();
  structure.sheets[0]!.tables.push(makeTable({ index: 2, name: "OtherTable", row_count: 3, column_count: 2 }));
  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation === "get_document_structure") return structuredClone(structure);
      if (request.operation === "update_table") {
        return {
          document_id: "DOC-1",
          sheet: "Main",
          table: makeTable({ name: request.args[3] || "Data", row_count: Number(request.args[4]), column_count: Number(request.args[5]) }),
        };
      }
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const grow = await h.call("numbers_update_table", {
    sheet: "Main",
    table: "Data",
    row_count: 6,
    header_row_count: 2,
    new_name: "Renamed",
  });
  assert.equal(grow.isError, false);
  assert.deepEqual(h.fake.callsFor("update_table")[0]!.args, [
    "DOC-1",
    "Main",
    "Data",
    "Renamed",
    "6",
    "4",
    "2",
    "0",
    "0",
  ]);

  const shrink = await h.call("numbers_update_table", { sheet: "Main", table: "Data", row_count: 3 });
  assert.equal(shrink.isError, false);
  assert.equal(shrink.data.status, "confirmation_required");
  assert.equal(shrink.data.preview.action, "shrink_table");
  assert.equal(shrink.data.preview.rows_removed, 2);
  assert.equal(shrink.data.preview.table.current.row_count, 5);
  assert.equal(shrink.data.preview.table.target.row_count, 3);
  assert.equal(h.fake.callsFor("update_table").length, 1);

  const confirmed = await h.call("numbers_update_table", {
    sheet: "Main",
    table: "Data",
    row_count: 3,
    confirm_token: shrink.data.confirmation_token,
  });
  assert.equal(confirmed.isError, false);
  assert.equal(confirmed.data.table.row_count, 3);
  assert.deepEqual(h.fake.callsFor("update_table")[1]!.args, [
    "DOC-1",
    "Main",
    "Data",
    "",
    "3",
    "4",
    "1",
    "0",
    "0",
  ]);

  const callsBefore = h.fake.callsFor("update_table").length;
  expectToolError(
    await h.call("numbers_update_table", { sheet: "Main", table: "Data", row_count: 1, header_row_count: 1 }),
    "INVALID_TABLE_DIMENSIONS",
  );
  expectToolError(
    await h.call("numbers_update_table", { sheet: "Main", table: "Data", new_name: "OtherTable", row_count: 3 }),
    "TABLE_ALREADY_EXISTS",
  );
  // These errors happen before a confirmation prompt and before update_table.
  assert.equal(h.fake.callsFor("update_table").length, callsBefore);
});

test("numbers_close_document confirms only discards of modified documents", async (t) => {
  const docs = [
    makeDoc({ id: "CLEAN", name: "clean.numbers", path: "/tmp/clean.numbers", modified: false }),
    makeDoc({ id: "DIRTY", name: "dirty.numbers", path: "/tmp/dirty.numbers", modified: true }),
    makeDoc({ id: "UNSAVED", name: "Unsaved", path: null, modified: true }),
  ];
  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation === "list_documents") return { documents: structuredClone(docs) };
      if (request.operation === "close_document") {
        return { mode: "closed", document: docs.find((doc) => doc.id === request.args[0]) };
      }
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const clean = await h.call("numbers_close_document", { document_id: "CLEAN" });
  assert.equal(clean.isError, false);
  assert.deepEqual(h.fake.callsFor("close_document")[0]!.args, ["CLEAN", "false"]);

  const discard = await h.call("numbers_close_document", { document_id: "DIRTY" });
  assert.equal(discard.data.status, "confirmation_required");
  assert.equal(discard.data.preview.action, "close_without_saving");
  assert.match(discard.data.preview.warning, /discarded/);
  assert.equal(h.fake.callsFor("close_document").length, 1);

  const discardConfirmed = await h.call("numbers_close_document", {
    document_id: "DIRTY",
    confirm_token: discard.data.confirmation_token,
  });
  assert.equal(discardConfirmed.isError, false);
  assert.deepEqual(h.fake.callsFor("close_document")[1]!.args, ["DIRTY", "false"]);

  const saveAndClose = await h.call("numbers_close_document", { document_id: "DIRTY", save: true });
  assert.equal(saveAndClose.isError, false);
  assert.deepEqual(h.fake.callsFor("close_document")[2]!.args, ["DIRTY", "true"]);

  expectToolError(await h.call("numbers_close_document", { document_id: "UNSAVED", save: true }), "UNSAVED_DOCUMENT");
  assert.equal(h.fake.callsFor("close_document").length, 3);

  const discardUnsaved = await h.call("numbers_close_document", { document_id: "UNSAVED" });
  assert.equal(discardUnsaved.data.status, "confirmation_required");
  assert.equal(discardUnsaved.data.preview.document.id, "UNSAVED");
});

test("numbers_save_document confirms overwrites, saves in place, and describes copies accurately", async (t) => {
  const dir = makeTempDir(t);
  const currentPath = path.join(dir, "book.numbers");
  const existingPath = path.join(dir, "existing.numbers");
  fs.writeFileSync(currentPath, "current");
  fs.writeFileSync(existingPath, "existing content");
  const docs = [
    makeDoc({ id: "SAVED", name: "book.numbers", path: currentPath, modified: false }),
    makeDoc({ id: "NEW", name: "Untitled", path: null, modified: true, index: 2 }),
  ];
  const h = await openHarness(t, {
    dir,
    handler: (request) => {
      if (request.operation === "list_documents") return { documents: structuredClone(docs) };
      if (request.operation === "save_document") {
        const doc = docs.find((item) => item.id === request.args[0])!;
        return { mode: request.args[1] ? "fake_saved" : "fake_in_place", target_path: request.args[1], document: doc };
      }
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const overwrite = await h.call("numbers_save_document", { document_id: "SAVED", path: existingPath });
  assert.equal(overwrite.data.status, "confirmation_required");
  assert.equal(overwrite.data.preview.action, "save_copy_overwrite_existing_file");
  assert.equal(overwrite.data.preview.existing_kind, "file");
  assert.equal(overwrite.data.preview.resulting_document_path, currentPath);
  assert.equal(fs.readFileSync(existingPath, "utf8"), "existing content");
  assert.equal(h.fake.callsFor("save_document").length, 0);

  const overwriteConfirmed = await h.call("numbers_save_document", {
    document_id: "SAVED",
    path: existingPath,
    confirm_token: overwrite.data.confirmation_token,
  });
  assert.equal(overwriteConfirmed.isError, false);
  assert.equal(overwriteConfirmed.data.target_path, existingPath);
  assert.deepEqual(h.fake.callsFor("save_document")[0]!.args, ["SAVED", existingPath]);

  const copy = await h.call("numbers_save_document", { document_id: "SAVED", path: path.join(dir, "new-copy") });
  assert.equal(copy.isError, false);
  assert.equal(copy.data.target_path, path.join(dir, "new-copy.numbers"));
  assert.deepEqual(h.fake.callsFor("save_document")[1]!.args, ["SAVED", path.join(dir, "new-copy.numbers")]);

  const inPlace = await h.call("numbers_save_document", { document_id: "SAVED" });
  assert.equal(inPlace.isError, false);
  assert.deepEqual(h.fake.callsFor("save_document")[2]!.args, ["SAVED", ""]);

  const sameFile = await h.call("numbers_save_document", { document_id: "SAVED", path: currentPath });
  assert.equal(sameFile.isError, false);
  assert.deepEqual(h.fake.callsFor("save_document")[3]!.args, ["SAVED", currentPath]);

  const firstSaveOverwrite = await h.call("numbers_save_document", { document_id: "NEW", path: existingPath });
  assert.equal(firstSaveOverwrite.data.status, "confirmation_required");
  assert.equal(firstSaveOverwrite.data.preview.action, "first_save_overwrite_existing_file");
  const firstSaveConfirmed = await h.call("numbers_save_document", {
    document_id: "NEW",
    path: existingPath,
    confirm_token: firstSaveOverwrite.data.confirmation_token,
  });
  assert.equal(firstSaveConfirmed.isError, false);
  assert.deepEqual(h.fake.callsFor("save_document")[4]!.args, ["NEW", existingPath]);

  expectToolError(await h.call("numbers_save_document", { document_id: "NEW" }), "NO_PATH");
  assert.equal(h.fake.callsFor("save_document").length, 5);

  // A directory is not a valid save target, even with confirmation.
  const directoryTarget = path.join(dir, "folder.numbers");
  fs.mkdirSync(directoryTarget);
  expectToolError(
    await h.call("numbers_save_document", { document_id: "NEW", path: directoryTarget }),
    "TARGET_NOT_A_FILE",
  );
});

// ---------------------------------------------------------------------------
// Export / import
// ---------------------------------------------------------------------------

test("numbers_export_document stages output, handles CSV file/directory layouts, and confirms overwrites", async (t) => {
  const dir = makeTempDir(t);
  const twoTables = makeStructure(
    [
      makeSheet("Main", [makeTable({ name: "Data", row_count: 2, column_count: 2, range: "A1:B2" })], {
        index: 1,
        active: true,
      }),
      makeSheet("Other", [makeTable({ name: "Table 1", row_count: 1, column_count: 1, range: "A1" })], { index: 2 }),
    ],
    { sheet_count: 2 },
  );
  const oneTable = makeStructure(
    [makeSheet("Main", [makeTable({ name: "Data", row_count: 2, column_count: 2, range: "A1:B2" })], { index: 1, active: true })],
    { sheet_count: 1 },
  );
  let currentStructure = twoTables;
  let failExport = false;
  let exportCount = 0;

  const h = await openHarness(t, {
    dir,
    handler: (request) => {
      if (request.operation === "get_document_structure") return structuredClone(currentStructure);
      if (request.operation === "export_document") {
        exportCount += 1;
        const stagingPath = request.args[1]!;
        const format = request.args[2]!;
        const tables = currentStructure.sheets.reduce((sum, sheet) => sum + sheet.tables.length, 0);
        if (format === "csv" && tables > 1) {
          fs.mkdirSync(stagingPath, { recursive: true });
          fs.writeFileSync(path.join(stagingPath, "Main-Data.csv"), "name;value\nAlice;42\n");
          fs.writeFileSync(path.join(stagingPath, "Other-Table 1.csv"), "h\nv\n");
        } else if (format === "csv") {
          fs.writeFileSync(stagingPath, "name;value\nAlice;42\n");
        } else {
          fs.writeFileSync(stagingPath, "PK-fake-xlsx-bytes");
        }
        if (failExport) throw new ToolError("NUMBERS_ERROR", "simulated export failure");
        return { document_id: "DOC-1", format, staged: true };
      }
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const hiddenEntries = (): string[] => fs.readdirSync(dir).filter((name) => name.startsWith(".numbers-mcp-"));

  // Multi-table CSV with a fresh path: a directory is produced without confirmation.
  const csvDir = path.join(dir, "report.csv");
  const exportedDir = await h.call("numbers_export_document", { format: "csv", path: csvDir });
  assert.equal(exportedDir.isError, false);
  assert.equal(exportedDir.data.kind, "directory");
  assert.equal(exportedDir.data.replaced_existing, false);
  assert.equal(exportedDir.data.total_tables, 2);
  assert.equal(exportedDir.data.files.length, 2);
  assert.equal(fs.statSync(csvDir).isDirectory(), true);
  assert.match(fs.readFileSync(path.join(csvDir, "Main-Data.csv"), "utf8"), /Alice;42/);
  const firstExportCall = h.fake.callsFor("export_document")[0]!;
  assert.equal(firstExportCall.args[0], "DOC-1");
  assert.equal(firstExportCall.args[2], "csv");
  assert.notEqual(firstExportCall.args[1], csvDir, "Numbers exports into a private staging path");
  assert.equal(fs.existsSync(firstExportCall.args[1]!), false, "staging path is renamed to the target");
  assert.deepEqual(hiddenEntries(), []);

  // Existing target: first call previews only, second call replaces it after backup.
  const existing = path.join(dir, "existing.csv");
  fs.writeFileSync(existing, "OLD CONTENT");
  const countBefore = exportCount;
  const preview = await h.call("numbers_export_document", { format: "csv", path: existing });
  assert.equal(preview.isError, false);
  assert.equal(preview.data.status, "confirmation_required");
  assert.equal(preview.data.preview.action, "export_overwrite");
  assert.equal(preview.data.preview.existing_kind, "file");
  assert.equal(preview.data.preview.output_kind, "directory");
  assert.equal(fs.readFileSync(existing, "utf8"), "OLD CONTENT");
  assert.equal(exportCount, countBefore, "preview must not run Numbers export");
  assert.deepEqual(hiddenEntries(), []);

  const replaced = await h.call("numbers_export_document", {
    format: "csv",
    path: existing,
    confirm_token: preview.data.confirmation_token,
  });
  assert.equal(replaced.isError, false);
  assert.equal(replaced.data.replaced_existing, true);
  assert.equal(replaced.data.kind, "directory");
  assert.equal(fs.statSync(existing).isDirectory(), true);
  assert.equal(fs.readFileSync(path.join(existing, "Other-Table 1.csv"), "utf8"), "h\nv\n");
  assert.deepEqual(hiddenEntries(), []);

  // XLSX is a single file.
  const xlsxPath = path.join(dir, "book.xlsx");
  const xlsx = await h.call("numbers_export_document", { format: "xlsx", path: xlsxPath });
  assert.equal(xlsx.isError, false);
  assert.equal(xlsx.data.kind, "file");
  assert.equal(xlsx.data.files.length, 1);
  assert.equal(xlsx.data.files[0].relative_path, "book.xlsx");
  assert.equal(fs.readFileSync(xlsxPath, "utf8"), "PK-fake-xlsx-bytes");

  // Single-table CSV is a file, not a directory.
  currentStructure = oneTable;
  const singleCsv = path.join(dir, "single.csv");
  const single = await h.call("numbers_export_document", { format: "csv", path: singleCsv });
  assert.equal(single.isError, false);
  assert.equal(single.data.kind, "file");
  assert.equal(single.data.files.length, 1);
  assert.equal(fs.statSync(singleCsv).isFile(), true);
  assert.match(fs.readFileSync(singleCsv, "utf8"), /Alice;42/);

  // A failed export must not clobber an existing target and must clean its staging output.
  const keep = path.join(dir, "keep.csv");
  fs.writeFileSync(keep, "KEEP");
  const keepPreview = await h.call("numbers_export_document", { format: "csv", path: keep });
  assert.equal(keepPreview.data.status, "confirmation_required");
  failExport = true;
  const failed = await h.call("numbers_export_document", {
    format: "csv",
    path: keep,
    confirm_token: keepPreview.data.confirmation_token,
  });
  expectToolError(failed, "NUMBERS_ERROR");
  assert.equal(fs.readFileSync(keep, "utf8"), "KEEP");
  assert.deepEqual(hiddenEntries(), []);
});

test("numbers_import_spreadsheet opens CSV/XLSX as a new unsaved document and returns its structure", async (t) => {
  const dir = makeTempDir(t);
  const csvPath = path.join(dir, "input.csv");
  const xlsxPath = path.join(dir, "input.xlsx");
  fs.writeFileSync(csvPath, "name,value\nAlice,42\n");
  fs.writeFileSync(xlsxPath, "fake");
  fs.writeFileSync(path.join(dir, "wrong.numbers"), "fake");

  const structure = makeStructure(
    [
      makeSheet("Sheet 1", [makeTable({ name: "input", row_count: 2, column_count: 2, header_row_count: 1, header_column_count: 0, range: "A1:B2" })], {
        index: 1,
        active: true,
      }),
    ],
    { id: "IMPORTED", name: "input", path: null, sheet_count: 1 },
  );
  let importCounter = 0;
  const importedDocs: DocumentSummary[] = [];
  const openedPaths: string[] = [];
  const opener: SpreadsheetOpener = {
    async open(filePath: string) {
      openedPaths.push(filePath);
      importCounter += 1;
      importedDocs.push(makeDoc({ id: `IMPORTED-${importCounter}`, name: "input", path: null }));
    },
  };
  const h = await openHarness(t, {
    dir,
    opener,
    handler: (request) => {
      if (request.operation === "list_documents") return { documents: structuredClone(importedDocs) };
      if (request.operation === "get_document_structure") {
        return structuredClone({ ...structure, id: request.args[0] ?? structure.id });
      }
      throw new Error(`unexpected operation ${request.operation}`);
    },
  });

  const csv = await h.call("numbers_import_spreadsheet", { path: csvPath });
  assert.equal(csv.isError, false);
  assert.equal(csv.data.format, "csv");
  assert.equal(csv.data.source_path, csvPath);
  assert.equal(csv.data.document.id, "IMPORTED-1");
  assert.equal(csv.data.document.sheets[0].tables[0].name, "input");
  assert.match(csv.data.note, /unsaved/);
  assert.deepEqual(openedPaths, [csvPath]);
  assert.equal(h.fake.callsFor("import_spreadsheet").length, 0, "import is handed off via LaunchServices, then discovered via AppleScript");

  const xlsx = await h.call("numbers_import_spreadsheet", { path: xlsxPath });
  assert.equal(xlsx.isError, false);
  assert.equal(xlsx.data.format, "xlsx");
  assert.equal(xlsx.data.document.id, "IMPORTED-2");
  assert.deepEqual(openedPaths, [csvPath, xlsxPath]);

  const callsBeforeInvalid = h.fake.calls.length;
  expectToolError(await h.call("numbers_import_spreadsheet", { path: path.join(dir, "wrong.numbers") }), "INVALID_EXTENSION");
  expectToolError(await h.call("numbers_import_spreadsheet", { path: path.join(dir, "missing.csv") }), "FILE_NOT_FOUND");
  const csvDir = path.join(dir, "folder.csv");
  fs.mkdirSync(csvDir);
  expectToolError(await h.call("numbers_import_spreadsheet", { path: csvDir }), "INVALID_PATH_KIND");
  assert.equal(openedPaths.length, 2, "invalid imports must not be handed to Numbers");
  assert.equal(h.fake.calls.length, callsBeforeInvalid, "invalid imports must not call AppleScript");
});

// ---------------------------------------------------------------------------
// Formatting and row/column additions
// ---------------------------------------------------------------------------

test("numbers_format_range forwards normalized enum/color arguments and reports applied fields", async (t) => {
  const h = await openHarness(t, {
    handler: (request) => {
      if (request.operation !== "format_range") throw new Error(`unexpected operation ${request.operation}`);
      return { document_id: "D", sheet: "S", table: "T", range: request.args[3], rows: 2, columns: 2, applied: true };
    },
  });

  const formatted = await h.call("numbers_format_range", {
    document_id: "D",
    sheet: "S",
    table: "T",
    range: "a1:b2",
    font_name: "Helvetica Neue",
    font_size: 12.5,
    format: "percent",
    alignment: "center",
    vertical_alignment: "bottom",
    text_color: "#ff0000",
    text_wrap: true,
  });
  assert.equal(formatted.isError, false);
  assert.deepEqual(formatted.data.applied, {
    font_name: "Helvetica Neue",
    font_size: 12.5,
    format: "percent",
    alignment: "center",
    vertical_alignment: "bottom",
    text_color: "#FF0000",
    text_wrap: true,
  });
  assert.deepEqual(h.fake.calls[0]!.args, [
    "D",
    "S",
    "T",
    "A1:B2",
    "1",
    "1",
    "2",
    "2",
    "Helvetica Neue",
    "12.5",
    "percent",
    "center",
    "bottom",
    "65535",
    "0",
    "0",
    "",
    "",
    "",
    "true",
  ]);

  const before = h.fake.calls.length;
  const missingProps = await h.call("numbers_format_range", { range: "A1:B2" });
  assert.equal(missingProps.isError, true);
  const badColor = await h.call("numbers_format_range", { range: "A1:B2", text_color: "#GGGGGG" });
  assert.equal(badColor.isError, true);
  const badEnum = await h.call("numbers_format_range", { range: "A1:B2", alignment: "diagonal" });
  assert.equal(badEnum.isError, true);
  assert.equal(h.fake.calls.length, before);
});

test("numbers_add_rows/columns support fast append and validated relative inserts", async (t) => {
  const h = await openHarness(t, {
    handler: (request) => {
      const rows = request.operation === "add_rows";
      const meta = makeTable({ name: "Data", row_count: rows ? 7 : 5, column_count: rows ? 4 : 6 });
      return {
        document_id: "DOC-1",
        sheet: "Main",
        table: meta,
        inserted_rows: 2,
        inserted_columns: 2,
      };
    },
  });

  const appendRows = await h.call("numbers_add_rows", { sheet: "Main", table: "Data", count: 2 });
  assert.equal(appendRows.isError, false);
  assert.deepEqual(h.fake.callsFor("add_rows")[0]!.args, ["", "Main", "Data", "2", "", "below"]);

  const insertRows = await h.call("numbers_add_rows", { sheet: "Main", table: "Data", count: 2, at_row: 3, where: "above" });
  assert.equal(insertRows.isError, false);
  assert.deepEqual(h.fake.callsFor("add_rows")[1]!.args, ["", "Main", "Data", "2", "3", "above"]);

  const defaultWhere = await h.call("numbers_add_rows", { sheet: "Main", table: "Data", count: 1, at_row: 2 });
  assert.equal(defaultWhere.isError, false);
  assert.deepEqual(h.fake.callsFor("add_rows")[2]!.args, ["", "Main", "Data", "1", "2", "below"]);

  const appendCols = await h.call("numbers_add_columns", { sheet: "Main", table: "Data", count: 2 });
  assert.equal(appendCols.isError, false);
  assert.deepEqual(h.fake.callsFor("add_columns")[0]!.args, ["", "Main", "Data", "2", "", "after"]);

  const insertCols = await h.call("numbers_add_columns", { sheet: "Main", table: "Data", count: 2, at_column: 1, where: "before" });
  assert.equal(insertCols.isError, false);
  assert.deepEqual(h.fake.callsFor("add_columns")[1]!.args, ["", "Main", "Data", "2", "1", "before"]);

  const callsBefore = h.fake.calls.length;
  const whereWithoutRef = await h.call("numbers_add_rows", { count: 1, where: "above" });
  assert.equal(whereWithoutRef.isError, true);
  const tooManyAt = await h.call("numbers_add_rows", { count: 251, at_row: 2 });
  expectToolError(tooManyAt, "LIMIT_EXCEEDED");
  assert.equal(h.fake.calls.length, callsBefore);
});
