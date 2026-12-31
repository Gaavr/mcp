import test from "node:test";
import assert from "node:assert/strict";
import {
  MAX_COLUMN,
  MAX_ROW,
  columnToLetters,
  formatCellRef,
  formatRangeRef,
  lettersToColumn,
  parseCellRef,
  parseRangeRef,
  rangeFromStart,
} from "../src/a1.js";

test("columnToLetters / lettersToColumn round-trip within Numbers limits", () => {
  assert.equal(columnToLetters(1), "A");
  assert.equal(columnToLetters(26), "Z");
  assert.equal(columnToLetters(27), "AA");
  assert.equal(columnToLetters(702), "ZZ");
  assert.equal(columnToLetters(703), "AAA");
  assert.equal(columnToLetters(MAX_COLUMN), "ALL");
  for (const column of [1, 2, 26, 27, 52, 53, 702, 703, 1000]) {
    assert.equal(lettersToColumn(columnToLetters(column)), column);
  }
  assert.throws(() => columnToLetters(0), /INVALID_COLUMN|between 1/);
  assert.throws(() => columnToLetters(MAX_COLUMN + 1), /between 1/);
  assert.throws(() => lettersToColumn("AAAA"), /Invalid column letters/);
  assert.throws(() => lettersToColumn("ZZZ"), /exceeds Numbers limit/);
});

test("parseCellRef accepts A1 notation with absolute markers and normalizes case", () => {
  assert.deepEqual(parseCellRef("a1"), { cell: "A1", row: 1, column: 1 });
  assert.deepEqual(parseCellRef(" $B$12 "), { cell: "B12", row: 12, column: 2 });
  assert.deepEqual(parseCellRef("AA10"), { cell: "AA10", row: 10, column: 27 });
  assert.deepEqual(parseCellRef("ALL1000000"), { cell: "ALL1000000", row: 1_000_000, column: 1_000 });
});

test("parseCellRef rejects malformed or out-of-limit references", () => {
  for (const bad of ["", "A0", "0A", "A", "1", "A-1", "A1:B2", "AAAA1", "A1000001", "A 1"]) {
    assert.throws(
      () => parseCellRef(bad),
      /Invalid cell reference|outside Numbers limits/,
      `expected ${JSON.stringify(bad)} to fail`,
    );
  }
  assert.throws(() => parseCellRef("ZZZ1"), /exceeds Numbers limit/);
});

test("parseRangeRef normalizes single cells and reversed rectangles", () => {
  const single = parseRangeRef(" b2 ");
  assert.equal(single.range, "B2");
  assert.equal(single.rows, 1);
  assert.equal(single.columns, 1);
  assert.equal(single.cellCount, 1);
  assert.equal(single.singleCell, true);
  assert.equal(single.startCell, "B2");

  const reversed = parseRangeRef("C3:A1");
  assert.equal(reversed.range, "A1:C3");
  assert.equal(reversed.rows, 3);
  assert.equal(reversed.columns, 3);
  assert.equal(reversed.cellCount, 9);
  assert.equal(reversed.singleCell, false);

  const mixed = parseRangeRef("B2:B5");
  assert.equal(mixed.range, "B2:B5");
  assert.equal(mixed.rows, 4);
  assert.equal(mixed.columns, 1);

  const wide = parseRangeRef("A1:$D$2");
  assert.equal(wide.range, "A1:D2");
});

test("parseRangeRef rejects unsupported range forms", () => {
  for (const bad of ["", "A:A", "1:2", "A1:", ":B2", "A1:B2:C3", "A1 B2", "A0:B2"]) {
    assert.throws(() => parseRangeRef(bad), /INVALID_RANGE|Invalid range|Invalid cell reference|non-empty/, `expected ${JSON.stringify(bad)} to fail`);
  }
});

test("formatCellRef / formatRangeRef format A1 references", () => {
  assert.equal(formatCellRef(3, 28), "AB3");
  assert.equal(formatRangeRef({ startRow: 1, startColumn: 1, endRow: 1, endColumn: 1 }), "A1");
  assert.equal(formatRangeRef({ startRow: 2, startColumn: 2, endRow: 4, endColumn: 3 }), "B2:C4");
  assert.throws(() => formatCellRef(0, 1), /between 1/);
});

test("rangeFromStart computes a rectangle and enforces sheet limits", () => {
  const range = rangeFromStart("B2", 2, 3);
  assert.equal(range.range, "B2:D3");
  assert.equal(range.startRow, 2);
  assert.equal(range.startColumn, 2);
  assert.equal(range.endColumn, 4);
  assert.equal(range.cellCount, 6);
  assert.throws(() => rangeFromStart("A1", 0, 1), /at least one/);
  assert.throws(() => rangeFromStart(`A${MAX_ROW}`, 2, 1), /exceeds Numbers limits/);
  assert.throws(() => rangeFromStart(`${columnToLetters(MAX_COLUMN)}1`, 1, 2), /exceeds Numbers limits/);
});
