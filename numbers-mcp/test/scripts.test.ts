import test from "node:test";
import assert from "node:assert/strict";
import * as AS from "../src/applescript/index.js";

const MARKER = 'ZZ" & (do shell script "touch /tmp/numbers-mcp-should-not-exist") & "ZZ';

function assertNoUserDataInSource(program: AS.AppleScriptProgram, label: string, marker = MARKER): void {
  assert.ok(program.args.includes(marker), `${label}: marker must be passed via argv`);
  assert.equal(program.script.includes(marker), false, `${label}: marker must not be interpolated into AppleScript`);
  assert.equal(/do shell script/i.test(program.script), false, `${label}: no do shell script`);
  assert.equal(/\brun script\b/i.test(program.script), false, `${label}: no run script`);
  assert.match(program.script, /tell application id "com\.apple\.Numbers"/);
  assert.match(program.script, /on run argv/);
}

test("every AppleScript builder keeps user-controlled values in argv, never in source", () => {
  const m = MARKER;
  const programs: [string, AS.AppleScriptProgram][] = [
    ["create_document", AS.createDocumentProgram(m, m)],
    ["open_document", AS.openDocumentProgram(m)],
    ["save_document", AS.saveDocumentProgram(m, m)],
    ["close_document", AS.closeDocumentProgram(m, true)],
    ["set_active_sheet", AS.setActiveSheetProgram(m, m)],
    ["get_document_structure", AS.getDocumentStructureProgram(m)],
    [
      "create_sheet",
      AS.createSheetProgram({
        docRef: m,
        sheetName: m,
        tableName: m,
        rowCount: "5",
        columnCount: "4",
        headerRowCount: "1",
        headerColumnCount: "0",
        footerRowCount: "0",
      }),
    ],
    ["rename_sheet", AS.renameSheetProgram(m, m, m)],
    ["delete_sheet", AS.deleteSheetProgram(m, m)],
    ["rename_table", AS.renameTableProgram(m, m, m, m)],
    [
      "update_table",
      AS.updateTableProgram({
        docRef: m,
        sheetRef: m,
        tableRef: m,
        newName: m,
        targetRowCount: "5",
        targetColumnCount: "4",
        targetHeaderRowCount: "1",
        targetHeaderColumnCount: "0",
        targetFooterRowCount: "0",
      }),
    ],
    ["read_cell", AS.readCellProgram(m, m, m, m, 1, 1)],
    [
      "read_range",
      AS.readRangeProgram({
        docRef: m,
        sheetRef: m,
        tableRef: m,
        range: m,
        startRow: 1,
        startColumn: 1,
        endRow: 1,
        endColumn: 1,
        includeFormulas: true,
        includeFormatted: true,
      }),
    ],
    ["write_cell", AS.writeCellProgram(m, m, m, m, 1, 1, m)],
    [
      "write_range",
      AS.writeRangeProgram({
        docRef: m,
        sheetRef: m,
        tableRef: m,
        range: m,
        startRow: 1,
        startColumn: 1,
        endRow: 1,
        endColumn: 1,
        columnCount: 1,
        tokens: [m],
      }),
    ],
    ["set_formula", AS.setFormulaProgram(m, m, m, m, 1, 1, m)],
    [
      "format_range",
      AS.formatRangeProgram({
        docRef: m,
        sheetRef: m,
        tableRef: m,
        range: m,
        startRow: 1,
        startColumn: 1,
        endRow: 1,
        endColumn: 1,
        fontName: m,
        fontSize: 12,
        format: m,
        alignment: m,
        verticalAlignment: m,
        textWrap: true,
      }),
    ],
    ["add_rows", AS.addRowsProgram(m, m, m, 1, null, "below")],
    ["add_rows_at", AS.addRowsProgram(m, m, m, 1, 2, "above")],
    ["add_columns", AS.addColumnsProgram(m, m, m, 1, null, "after")],
    ["add_columns_at", AS.addColumnsProgram(m, m, m, 1, 2, "before")],
    ["remove_rows", AS.removeRowsProgram(m, m, m, 1, 1)],
    ["remove_columns", AS.removeColumnsProgram(m, m, m, 1, 1)],
    ["export_document_csv", AS.exportDocumentProgram(m, m, "csv")],
    ["export_document_xlsx", AS.exportDocumentProgram(m, m, "xlsx")],
  ];

  for (const [label, program] of programs) {
    assertNoUserDataInSource(program, label);
  }
});

test("list_documents has no arguments and produces a static self-contained program", () => {
  const program = AS.listDocumentsProgram();
  assert.deepEqual(program.args, []);
  assert.equal(program.script.includes("on run argv"), true);
  assert.match(program.script, /my docSummaryJSON/);
});

test("builder argument layouts are stable for command wrappers", () => {
  assert.deepEqual(AS.closeDocumentProgram("DOC", true).args, ["DOC", "true"]);
  assert.deepEqual(AS.closeDocumentProgram("DOC", false).args, ["DOC", "false"]);
  assert.deepEqual(AS.addRowsProgram("D", "S", "T", 3, null, "below").args, ["D", "S", "T", "3", "", "below"]);
  assert.deepEqual(AS.addRowsProgram("D", "S", "T", 3, 2, "above").args, ["D", "S", "T", "3", "2", "above"]);
  assert.deepEqual(AS.addColumnsProgram("D", "S", "T", 2, 1, "before").args, ["D", "S", "T", "2", "1", "before"]);
  assert.deepEqual(AS.exportDocumentProgram("D", "/tmp/out.csv", "csv").args, ["D", "/tmp/out.csv", "csv"]);
  const write = AS.writeCellProgram("D", "S", "T", "B2", 2, 2, "N42");
  assert.deepEqual(write.args, ["D", "S", "T", "B2", "2", "2", "N42"]);
});
