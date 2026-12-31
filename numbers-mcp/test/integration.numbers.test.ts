import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { InMemoryTransport } from "@modelcontextprotocol/sdk/inMemory.js";
import { createNumbersServer } from "../src/server.js";
import { loadConfig } from "../src/config.js";
import type { DocumentStructure } from "../src/types.js";

const enabled =
  process.env.NUMBERS_MCP_RUN_INTEGRATION === "1" &&
  process.platform === "darwin" &&
  fs.existsSync("/usr/bin/osascript");

const CLOSE_SCRIPT = `on run argv
	tell application id "com.apple.Numbers"
		repeat with theId in argv
			try
				close (document id ((contents of theId) as text)) saving no
			end try
		end repeat
	end tell
end run`;

/**
 * Live integration test against Apple Numbers.
 * Enabled only with NUMBERS_MCP_RUN_INTEGRATION=1 on macOS. Every document it
 * creates is tracked and closed in cleanup; existing user documents are never
 * modified. Runs under a unique temporary allowed directory.
 */
test(
  "live Apple Numbers integration: documents, tables, cells, formulas, formatting, rows/columns, export/import",
  { skip: enabled ? false : "Set NUMBERS_MCP_RUN_INTEGRATION=1 on macOS with Apple Numbers installed" },
  async (t) => {
    const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "numbers-mcp-integration-")));
    const createdDocIds: string[] = [];
    const config = loadConfig({
      NUMBERS_MCP_ALLOWED_DIRS: dir,
      NUMBERS_MCP_ELICITATION: "0",
      NUMBERS_MCP_TIMEOUT_MS: "60000",
      NUMBERS_MCP_MAX_CELLS: "5000",
    } as NodeJS.ProcessEnv);
    const handle = createNumbersServer({ config });
    const [clientTransport, serverTransport] = InMemoryTransport.createLinkedPair();
    const client = new Client({ name: "numbers-mcp-integration-client", version: "1.0.0" }, { capabilities: {} });
    await Promise.all([handle.mcpServer.connect(serverTransport), client.connect(clientTransport)]);

    t.after(async () => {
      try {
        await client.close();
      } catch {
        // ignore
      }
      if (createdDocIds.length > 0) {
        try {
          execFileSync("/usr/bin/osascript", ["-e", CLOSE_SCRIPT, "--", ...new Set(createdDocIds)], {
            timeout: 30_000,
            stdio: "ignore",
          });
        } catch {
          // Best-effort cleanup of test-created documents only.
        }
      }
      fs.rmSync(dir, { recursive: true, force: true });
    });

    interface Outcome {
      isError: boolean;
      text: string;
      data: any;
    }

    async function call(name: string, args: Record<string, unknown> = {}): Promise<Outcome> {
      const result = (await client.callTool({ name, arguments: args })) as {
        content?: Array<{ type: string; text?: string }>;
        isError?: boolean;
      };
      const text = result.content?.find((block) => block.type === "text")?.text ?? "";
      let data: any;
      try {
        data = JSON.parse(text);
      } catch {
        data = undefined;
      }
      return { isError: Boolean(result.isError), text, data };
    }

    async function ok(name: string, args: Record<string, unknown> = {}): Promise<any> {
      const outcome = await call(name, args);
      assert.equal(outcome.isError, false, `${name} failed: ${outcome.text}`);
      return outcome.data;
    }

    async function expectError(name: string, args: Record<string, unknown>, code: string): Promise<Outcome> {
      const outcome = await call(name, args);
      assert.equal(outcome.isError, true, `${name} unexpectedly succeeded: ${outcome.text}`);
      assert.equal(outcome.data?.error?.code, code, `unexpected error payload: ${outcome.text}`);
      return outcome;
    }

    async function closeDiscard(documentId: string, knownModified = false): Promise<void> {
      let closed = await ok("numbers_close_document", { document_id: documentId });
      if (closed.status === "confirmation_required") {
        assert.equal(knownModified || closed.preview.action === "close_without_saving", true);
        closed = await ok("numbers_close_document", {
          document_id: documentId,
          confirm_token: closed.confirmation_token,
        });
      }
      assert.ok(closed.mode === "closed_clean" || closed.mode === "discarded_changes");
    }

    const mainPath = path.join(dir, "integration-main.numbers");
    let docId = "";
    let singleId: string | undefined;
    await t.test("documents, sheets and tables", async () => {
      await expectError(
        "numbers_create_document",
        { path: path.join(dir, "..", "outside-integration.numbers") },
        "PATH_NOT_ALLOWED",
      );

      const created = await ok("numbers_create_document", { path: mainPath });
      const id = created.document.id;
      createdDocIds.push(id);
      assert.equal(created.saved_to, mainPath);
      assert.equal(created.document.path, mainPath);
      assert.equal(created.document.sheet_count, 1);
      assert.equal(fs.existsSync(mainPath), true);

      await expectError("numbers_create_document", { path: mainPath }, "FILE_EXISTS");

      let structure = await ok("numbers_get_document_structure", { document_id: id });
      assert.equal(structure.sheets.length, 1);
      assert.equal(structure.sheets[0].name, "Sheet 1");
      assert.equal(structure.sheets[0].tables[0].name, "Table 1");
      assert.equal(structure.sheets[0].tables[0].row_count, 22);
      assert.equal(structure.sheets[0].tables[0].column_count, 7);

      const table = await ok("numbers_create_table", {
        document_id: id,
        sheet: "Data",
        table: "Sales",
        row_count: 6,
        column_count: 4,
        header_row_count: 1,
        header_column_count: 0,
        footer_row_count: 1,
      });
      assert.equal(table.sheet_name, "Data");
      assert.deepEqual(
        {
          rows: table.table.row_count,
          columns: table.table.column_count,
          headerRows: table.table.header_row_count,
          headerCols: table.table.header_column_count,
          footerRows: table.table.footer_row_count,
        },
        { rows: 6, columns: 4, headerRows: 1, headerCols: 0, footerRows: 1 },
      );

      await ok("numbers_set_active_sheet", { document_id: id, sheet: "Data" });
      structure = await ok("numbers_get_document_structure", { document_id: id });
      assert.equal(structure.active_sheet, "Data");
      assert.equal(structure.sheets.find((sheet: any) => sheet.name === "Data")?.active, true);

      await ok("numbers_create_sheet", { document_id: id, name: "Scratch", table_name: "ScratchTable" });
      structure = await ok("numbers_get_document_structure", { document_id: id });
      const scratch = structure.sheets.find((sheet: any) => sheet.name === "Scratch");
      assert.equal(scratch?.tables[0]?.name, "ScratchTable");

      await ok("numbers_rename_sheet", { document_id: id, sheet: "Scratch", new_name: "Temp" });
      await expectError("numbers_rename_sheet", { document_id: id, sheet: "Temp", new_name: "Data" }, "SHEET_ALREADY_EXISTS");

      await ok("numbers_rename_table", { document_id: id, sheet: "Data", table: "Sales", new_name: "SalesFinal" });
      await expectError(
        "numbers_rename_table",
        { document_id: id, sheet: "Data", table: "MissingTable", new_name: "Whatever" },
        "TABLE_NOT_FOUND",
      );

      const tempPreview = await ok("numbers_delete_sheet", { document_id: id, sheet: "Temp" });
      assert.equal(tempPreview.status, "confirmation_required");
      structure = await ok("numbers_get_document_structure", { document_id: id });
      assert.ok(structure.sheets.some((sheet: any) => sheet.name === "Temp"), "preview must not delete");
      const tempDeleted = await ok("numbers_delete_sheet", {
        document_id: id,
        sheet: "Temp",
        confirm_token: tempPreview.confirmation_token,
      });
      assert.equal(tempDeleted.deleted_sheet.name, "Temp");
      structure = await ok("numbers_get_document_structure", { document_id: id });
      assert.equal(structure.sheets.some((sheet: any) => sheet.name === "Temp"), false);
      // The spent token (issued for Temp) cannot be replayed for another sheet or reused.
      await expectError(
        "numbers_delete_sheet",
        { document_id: id, sheet: "Data", confirm_token: tempPreview.confirmation_token },
        "CONFIRMATION_INVALID",
      );
      structure = await ok("numbers_get_document_structure", { document_id: id });
      assert.equal(structure.sheets.some((sheet: any) => sheet.name === "Data"), true);
      docId = id;
    });

    const sheet = "Data";
    const table = "SalesFinal";

    await t.test("cells, ranges, literal text, booleans and formulas", async () => {
      const written = await ok("numbers_write_range", {
        document_id: docId,
        sheet,
        table,
        start_cell: "A1",
        values: [
          ["Item", "Qty", "Price", "Active"],
          ["Widget", 10, 1.5, true],
          ["Gadget", 5, 2.25, false],
          ["Total", { formula: "=SUM(B2:B3)" }, { formula: "=SUM(C2:C3)" }, null],
        ],
      });
      assert.deepEqual(written.values, [
        ["Item", "Qty", "Price", "Active"],
        ["Widget", 10, 1.5, true],
        ["Gadget", 5, 2.25, false],
        ["Total", 15, 3.75, null],
      ]);

      const read = await ok("numbers_read_range", {
        document_id: docId,
        sheet,
        table,
        range: "A1:D4",
        include_formulas: true,
        include_formatted: true,
      });
      assert.deepEqual(read.values, written.values);
      assert.equal(read.formulas[0][0], null);
      assert.equal(read.formulas[1][3], null);
      assert.match(read.formulas[3][1], /^=SUM\(B2:B3\)$/);
      assert.match(read.formulas[3][2], /^=SUM\(C2:C3\)$/);
      assert.equal(typeof read.formatted_values[1][2], "string");
      assert.equal(typeof read.formatted_values[1][3], "string");

      const boolCell = await ok("numbers_read_cell", { document_id: docId, sheet, table, cell: "D2" });
      assert.equal(boolCell.value, true);
      assert.equal(boolCell.formula, null);
      const falseCell = await ok("numbers_read_cell", { document_id: docId, sheet, table, cell: "C3" });
      assert.equal(falseCell.value, 2.25);
      const numericCell = await ok("numbers_read_cell", { document_id: docId, sheet, table, cell: "B2" });
      assert.equal(numericCell.value, 10);
      assert.equal(numericCell.cell, "B2");
      assert.equal(numericCell.formula, null);

      const formulas = await ok("numbers_get_formula", { document_id: docId, sheet, table, range: "B4:C4" });
      assert.equal(formulas.formulas[0][0], "=SUM(B2:B3)");
      assert.equal(formulas.formulas[0][1], "=SUM(C2:C3)");

      // Literal strings are never evaluated as formulas or coerced to numbers,
      // and overwriting text cells repeatedly must not accumulate apostrophes.
      await ok("numbers_write_range", {
        document_id: docId,
        sheet,
        table,
        start_cell: "A5",
        values: [["=1+1", "-1"]],
      });
      let literal = await ok("numbers_read_range", { document_id: docId, sheet, table, range: "A5:B5", include_formulas: true });
      assert.deepEqual(literal.values, [["=1+1", "-1"]]);
      assert.deepEqual(literal.formulas, [[null, null]]);

      await ok("numbers_write_range", {
        document_id: docId,
        sheet,
        table,
        start_cell: "A5",
        values: [["42", "plain text"]],
      });
      literal = await ok("numbers_read_range", { document_id: docId, sheet, table, range: "A5:B5" });
      assert.deepEqual(literal.values, [["42", "plain text"]]);

      const single = await ok("numbers_write_cell", { document_id: docId, sheet, table, cell: "A5", value: null });
      assert.equal(single.value, null);
      const singleText = await ok("numbers_write_cell", { document_id: docId, sheet, table, cell: "A5", value: "=2+2" });
      assert.equal(singleText.value, "=2+2");
      assert.equal(singleText.formula, null);
      // A formula or number assigned after literal text must escape the Text cell format.
      const formulaAfterText = await ok("numbers_set_formula", {
        document_id: docId,
        sheet,
        table,
        cell: "A5",
        formula: "=2+2",
      });
      assert.equal(formulaAfterText.value, 4);
      assert.equal(formulaAfterText.formula, "=2+2");
      await ok("numbers_write_cell", { document_id: docId, sheet, table, cell: "A5", value: null });

      // Bad formulas are rejected by Numbers and restored (single cell and block).
      await ok("numbers_set_formula", { document_id: docId, sheet, table, cell: "D2", formula: "=B2*C2" });
      const computed = await ok("numbers_read_cell", { document_id: docId, sheet, table, cell: "D2" });
      assert.equal(computed.value, 15);
      assert.match(computed.formula, /^=B2×C2$/);

      await expectError(
        "numbers_set_formula",
        { document_id: docId, sheet, table, cell: "C2", formula: "=1+" },
        "FORMULA_NOT_APPLIED",
      );
      const preserved = await ok("numbers_read_cell", { document_id: docId, sheet, table, cell: "C2" });
      assert.equal(preserved.value, 1.5);
      assert.equal(preserved.formula, null);

      await ok("numbers_write_range", {
        document_id: docId,
        sheet,
        table,
        start_cell: "B5",
        values: [[7, 8]],
      });
      await expectError(
        "numbers_write_range",
        {
          document_id: docId,
          sheet,
          table,
          start_cell: "B5",
          values: [[{ formula: "=1+1" }, { formula: "=1+" }, 999]],
        },
        "FORMULA_NOT_APPLIED",
      );
      const rollback = await ok("numbers_read_range", {
        document_id: docId,
        sheet,
        table,
        range: "B5:D5",
        include_formulas: true,
      });
      assert.deepEqual(rollback.values, [[7, 8, null]]);
      assert.deepEqual(rollback.formulas, [[null, null, null]]);

      await expectError(
        "numbers_read_range",
        { document_id: docId, sheet, table, range: "A1:D7" },
        "RANGE_OUT_OF_BOUNDS",
      );
      await expectError(
        "numbers_write_range",
        { document_id: docId, sheet, table, start_cell: "A7", values: [[1]] },
        "RANGE_OUT_OF_BOUNDS",
      );
      await expectError(
        "numbers_read_cell",
        { document_id: docId, sheet, table, cell: "E2" },
        "CELL_OUT_OF_BOUNDS",
      );
    });

    await t.test("formatting", async () => {
      const percent = await ok("numbers_format_range", {
        document_id: docId,
        sheet,
        table,
        range: "C2:C3",
        format: "percent",
        alignment: "right",
      });
      assert.equal(percent.applied.format, "percent");
      assert.equal(percent.applied.alignment, "right");
      const percentCell = await ok("numbers_read_cell", { document_id: docId, sheet, table, cell: "C2" });
      assert.equal(percentCell.value, 1.5);
      assert.match(String(percentCell.formatted_value), /%/);
      await ok("numbers_read_range", { document_id: docId, sheet, table, range: "C2:D2", include_formatted: true });

      const headerStyle = await ok("numbers_format_range", {
        document_id: docId,
        sheet,
        table,
        range: "A1:D1",
        font_name: "Helvetica Neue",
        font_size: 13,
        format: "text",
        alignment: "center",
        vertical_alignment: "center",
        text_color: "#FFFFFF",
        background_color: "#1F4E78",
        text_wrap: true,
      });
      assert.equal(headerStyle.applied.font_name, "Helvetica Neue");
      assert.equal(headerStyle.applied.font_size, 13);
      assert.equal(headerStyle.applied.text_color, "#FFFFFF");
      assert.equal(headerStyle.applied.background_color, "#1F4E78");
      assert.equal(headerStyle.applied.text_wrap, true);

      // Number formats are restored/ignored gracefully; raw values remain unchanged.
      const raw = await ok("numbers_read_cell", { document_id: docId, sheet, table, cell: "B2" });
      assert.equal(raw.value, 10);
    });

    await t.test("rows and columns: add, remove with confirmation, resize and rename", async () => {
      const appended = await ok("numbers_add_rows", { document_id: docId, sheet, table, count: 2 });
      assert.equal(appended.table.row_count, 8);
      assert.equal(appended.table.footer_row_count, 1);
      await ok("numbers_write_range", {
        document_id: docId,
        sheet,
        table,
        start_cell: "A6",
        values: [["new6", "x"], ["new7", "y"]],
      });

      const inserted = await ok("numbers_add_rows", { document_id: docId, sheet, table, count: 1, at_row: 3, where: "above" });
      assert.equal(inserted.table.row_count, 9);

      const colsAppended = await ok("numbers_add_columns", { document_id: docId, sheet, table, count: 1 });
      assert.equal(colsAppended.table.column_count, 5);
      const colsInserted = await ok("numbers_add_columns", {
        document_id: docId,
        sheet,
        table,
        count: 1,
        at_column: 2,
        where: "before",
      });
      assert.equal(colsInserted.table.column_count, 6);

      const removeColsPreview = await ok("numbers_remove_columns", {
        document_id: docId,
        sheet,
        table,
        start_column: 5,
        count: 2,
      });
      assert.equal(removeColsPreview.status, "confirmation_required");
      assert.equal(removeColsPreview.preview.resulting_column_count, 4);
      let structure: DocumentStructure = await ok("numbers_get_document_structure", { document_id: docId });
      let meta = structure.sheets.find((item: any) => item.name === sheet)!.tables[0]!;
      assert.equal(meta.column_count, 6, "preview must not remove columns");
      const removedCols = await ok("numbers_remove_columns", {
        document_id: docId,
        sheet,
        table,
        start_column: 5,
        count: 2,
        confirm_token: removeColsPreview.confirmation_token,
      });
      assert.equal(removedCols.table.column_count, 4);

      const removeRowOnePreview = await ok("numbers_remove_rows", {
        document_id: docId,
        sheet,
        table,
        start_row: 3,
        count: 1,
      });
      assert.equal(removeRowOnePreview.status, "confirmation_required");
      await ok("numbers_remove_rows", {
        document_id: docId,
        sheet,
        table,
        start_row: 3,
        count: 1,
        confirm_token: removeRowOnePreview.confirmation_token,
      });
      const removeRowsPreview = await ok("numbers_remove_rows", {
        document_id: docId,
        sheet,
        table,
        start_row: 6,
        count: 2,
      });
      assert.equal(removeRowsPreview.preview.resulting_row_count, 6);
      const removedRows = await ok("numbers_remove_rows", {
        document_id: docId,
        sheet,
        table,
        start_row: 6,
        count: 2,
        confirm_token: removeRowsPreview.confirmation_token,
      });
      assert.equal(removedRows.table.row_count, 6);
      assert.equal(removedRows.table.footer_row_count, 1);

      await expectError(
        "numbers_remove_rows",
        { document_id: docId, sheet, table, start_row: 1, count: 6 },
        "LAST_ROW",
      );

      // Non-shrinking resize: grow rows/columns and adjust header columns/footer (no confirmation).
      const grown = await ok("numbers_update_table", {
        document_id: docId,
        sheet,
        table,
        row_count: 7,
        column_count: 5,
        header_row_count: 1,
        header_column_count: 1,
        footer_row_count: 0,
      });
      assert.deepEqual(
        [grown.table.row_count, grown.table.column_count, grown.table.header_column_count, grown.table.footer_row_count],
        [7, 5, 1, 0],
      );

      // Shrinking needs confirmation; preview alone changes nothing.
      const shrinkPreview = await ok("numbers_update_table", {
        document_id: docId,
        sheet,
        table,
        row_count: 4,
        column_count: 3,
      });
      assert.equal(shrinkPreview.status, "confirmation_required");
      assert.equal(shrinkPreview.preview.rows_removed, 3);
      assert.equal(shrinkPreview.preview.columns_removed, 2);
      structure = await ok("numbers_get_document_structure", { document_id: docId });
      meta = structure.sheets.find((item: any) => item.name === sheet)!.tables[0]!;
      assert.deepEqual([meta.row_count, meta.column_count], [7, 5], "preview must not shrink the table");
      const shrunk = await ok("numbers_update_table", {
        document_id: docId,
        sheet,
        table,
        row_count: 4,
        column_count: 3,
        confirm_token: shrinkPreview.confirmation_token,
      });
      assert.deepEqual([shrunk.table.row_count, shrunk.table.column_count], [4, 3]);

      const renamed = await ok("numbers_rename_table", { document_id: docId, sheet, table, new_name: "SalesReport" });
      assert.equal(renamed.table.name, "SalesReport");
      await ok("numbers_rename_table", { document_id: docId, sheet, table: "SalesReport", new_name: table });
      await expectError("numbers_update_table", { document_id: docId, sheet, table, row_count: 1 }, "INVALID_TABLE_DIMENSIONS");
    });

    await t.test("CSV and XLSX export, import, and overwrite confirmation", async () => {
      // Main document has two tables -> CSV export is a directory.
      const multiCsvPath = path.join(dir, "multi-export.csv");
      const multi = await ok("numbers_export_document", { document_id: docId, format: "csv", path: multiCsvPath });
      assert.equal(multi.kind, "directory");
      assert.equal(multi.replaced_existing, false);
      assert.equal(multi.total_tables, 2);
      assert.equal(multi.files.length, 2);
      for (const file of multi.files) {
        assert.equal(fs.existsSync(file.path), true);
        assert.ok(file.size_bytes > 0);
      }

      const mainStructure: DocumentStructure = await ok("numbers_get_document_structure", { document_id: docId });
      assert.equal(mainStructure.sheets.reduce((sum: number, item: any) => sum + item.tables.length, 0), 2);

      // Single-table document for clean CSV/XLSX exports and imports.
      const singlePath = path.join(dir, "single.numbers");
      const singleDoc = await ok("numbers_create_document", { path: singlePath });
      const createdSingleId = singleDoc.document.id;
      singleId = createdSingleId;
      createdDocIds.push(createdSingleId);
      await ok("numbers_write_range", {
        document_id: createdSingleId,
        sheet: "Sheet 1",
        table: "Table 1",
        start_cell: "B2",
        values: [
          ["Name", "Score"],
          ["Alice", 42],
          ["Bob", 17.5],
        ],
      });

      const csvPath = path.join(dir, "single.csv");
      const csv = await ok("numbers_export_document", { document_id: createdSingleId, format: "csv", path: csvPath });
      assert.equal(csv.kind, "file");
      assert.equal(csv.files.length, 1);
      assert.equal(csv.files[0].path, csvPath);
      assert.match(fs.readFileSync(csvPath, "utf8"), /Alice/);
      const originalCsvBytes = fs.readFileSync(csvPath);

      // Overwrite existing CSV: preview first, then confirmed replacement.
      const preview = await ok("numbers_export_document", { document_id: createdSingleId, format: "csv", path: csvPath });
      assert.equal(preview.status, "confirmation_required");
      assert.equal(preview.preview.action, "export_overwrite");
      assert.equal(preview.preview.existing_kind, "file");
      assert.equal(preview.preview.output_kind, "file");
      assert.deepEqual(fs.readFileSync(csvPath), originalCsvBytes, "preview must not alter the existing file");
      const replaced = await ok("numbers_export_document", {
        document_id: createdSingleId,
        format: "csv",
        path: csvPath,
        confirm_token: preview.confirmation_token,
      });
      assert.equal(replaced.kind, "file");
      assert.equal(replaced.replaced_existing, true);
      assert.equal(fs.statSync(csvPath).isFile(), true);
      assert.equal(fs.readdirSync(dir).some((name) => name.startsWith(".numbers-mcp-")), false);

      const xlsxPath = path.join(dir, "single.xlsx");
      const xlsx = await ok("numbers_export_document", { document_id: createdSingleId, format: "xlsx", path: xlsxPath });
      assert.equal(xlsx.kind, "file");
      assert.equal(xlsx.files.length, 1);
      assert.equal(fs.readFileSync(xlsxPath).subarray(0, 2).toString("utf8"), "PK");

      // CSV import creates a new unsaved document; verify the exported data is readable.
      const importedCsv = await ok("numbers_import_spreadsheet", { path: csvPath });
      assert.equal(importedCsv.format, "csv");
      assert.equal(importedCsv.source_path, csvPath);
      assert.equal(importedCsv.document.path, null);
      const importedCsvId = importedCsv.document.id;
      createdDocIds.push(importedCsvId);
      const importedTable = importedCsv.document.sheets[0].tables[0];
      const importedValues = await ok("numbers_read_range", {
        document_id: importedCsvId,
        sheet: importedCsv.document.sheets[0].name,
        table: importedTable.name,
        range: importedTable.range,
      });
      assert.ok(importedValues.values.flat().includes("Alice"), "imported CSV should contain Alice");
      assert.ok(importedValues.values.flat().includes("Bob"), "imported CSV should contain Bob");
      await closeDiscard(importedCsvId);

      const importedXlsx = await ok("numbers_import_spreadsheet", { path: xlsxPath });
      assert.equal(importedXlsx.format, "xlsx");
      assert.equal(importedXlsx.document.path, null);
      assert.ok(importedXlsx.document.sheets.length >= 1);
      assert.ok(importedXlsx.document.sheets.some((item: any) => item.tables.length > 0));
      createdDocIds.push(importedXlsx.document.id);
      await closeDiscard(importedXlsx.document.id);

      // Leave the single-table document open for the save/open tests below.
      await ok("numbers_save_document", { document_id: createdSingleId });
    });

    await t.test("save, save copy, close, open, and already-open detection", async () => {
      const mainInfo = await ok("numbers_get_document_structure", { document_id: docId });
      assert.equal(mainInfo.path, mainPath);

      // Save in place and save a copy; copy does not change the open document's path.
      const saved = await ok("numbers_save_document", { document_id: docId });
      assert.equal(saved.document.path, mainPath);
      const copyPath = path.join(dir, "main-copy.numbers");
      const copy = await ok("numbers_save_document", { document_id: docId, path: copyPath });
      assert.equal(copy.mode, "copy_saved");
      assert.equal(copy.document.path, mainPath);
      assert.equal(fs.existsSync(copyPath), true);

      // Overwriting an existing file requires confirmation.
      const before = fs.readFileSync(copyPath);
      const copyPreview = await ok("numbers_save_document", { document_id: docId, path: copyPath });
      assert.equal(copyPreview.status, "confirmation_required");
      assert.equal(copyPreview.preview.action, "save_copy_overwrite_existing_file");
      assert.deepEqual(fs.readFileSync(copyPath), before);
      const overwritten = await ok("numbers_save_document", {
        document_id: docId,
        path: copyPath,
        confirm_token: copyPreview.confirmation_token,
      });
      assert.equal(overwritten.mode, "copy_saved");
      assert.ok(fs.statSync(copyPath).size > 0, "confirmed copy should exist and be non-empty");

      // A separate saved-and-closed document can be reopened and is detected as already open.
      const reopenPath = path.join(dir, "reopen.numbers");
      const reopenDoc = await ok("numbers_create_document", { path: reopenPath });
      const reopenId = reopenDoc.document.id;
      createdDocIds.push(reopenId);
      await ok("numbers_write_cell", {
        document_id: reopenId,
        sheet: "Sheet 1",
        table: "Table 1",
        cell: "B2",
        value: "persisted",
      });
      const closedWithSave = await ok("numbers_close_document", { document_id: reopenId, save: true });
      assert.equal(closedWithSave.mode, "saved_and_closed");

      const opened = await ok("numbers_open_document", { path: reopenPath });
      assert.equal(opened.already_open, false);
      assert.equal(opened.document.path, reopenPath);
      const openedId = opened.document.id;
      createdDocIds.push(openedId);
      const persisted = await ok("numbers_read_cell", {
        document_id: openedId,
        sheet: "Sheet 1",
        table: "Table 1",
        cell: "B2",
      });
      assert.equal(persisted.value, "persisted");
      const openedAgain = await ok("numbers_open_document", { path: reopenPath });
      assert.equal(openedAgain.already_open, true);
      assert.equal(openedAgain.document.id, openedId);
      const closedClean = await ok("numbers_close_document", { document_id: openedId });
      assert.equal(closedClean.mode, "closed_clean");

      // Close without saving a modified document: preview first, then discard after confirmation.
      const discardPath = path.join(dir, "discard.numbers");
      const discardDoc = await ok("numbers_create_document", { path: discardPath });
      const discardId = discardDoc.document.id;
      createdDocIds.push(discardId);
      await ok("numbers_write_cell", {
        document_id: discardId,
        sheet: "Sheet 1",
        table: "Table 1",
        cell: "B2",
        value: "should be discarded",
      });
      const discardPreview = await ok("numbers_close_document", { document_id: discardId });
      assert.equal(discardPreview.status, "confirmation_required");
      assert.equal(discardPreview.preview.action, "close_without_saving");
      const discarded = await ok("numbers_close_document", {
        document_id: discardId,
        confirm_token: discardPreview.confirmation_token,
      });
      assert.equal(discarded.mode, "discarded_changes");

      const reopenedDiscard = await ok("numbers_open_document", { path: discardPath });
      createdDocIds.push(reopenedDiscard.document.id);
      const discardedValue = await ok("numbers_read_cell", {
        document_id: reopenedDiscard.document.id,
        sheet: "Sheet 1",
        table: "Table 1",
        cell: "B2",
      });
      assert.equal(discardedValue.value, null);
      await ok("numbers_close_document", { document_id: reopenedDiscard.document.id });

      // Close main and single docs at the end of their lifecycle.
      await ok("numbers_close_document", { document_id: docId, save: true });
      assert.ok(singleId, "single-table document id should have been recorded");
      await ok("numbers_close_document", { document_id: singleId, save: true });
    });

    await t.test("document template creation (when English template names are installed)", async (st) => {
      const templatePath = path.join(dir, "template-budget.numbers");
      const created = await call("numbers_create_document", { template: "Personal Budget", path: templatePath });
      if (created.isError && created.data?.error?.code === "TEMPLATE_NOT_FOUND") {
        st.skip("The installed Numbers localization has no template named 'Personal Budget'.");
        return;
      }
      assert.equal(created.isError, false, created.text);
      createdDocIds.push(created.data.document.id);
      assert.equal(created.data.document.path, templatePath);
      const structure: DocumentStructure = await ok("numbers_get_document_structure", {
        document_id: created.data.document.id,
      });
      assert.ok(structure.sheets.length >= 2);
      assert.ok(structure.sheets.some((item: any) => item.tables.length > 0));
      await closeDiscard(created.data.document.id);
    });
  },
);
