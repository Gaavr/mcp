import test from "node:test";
import assert from "node:assert/strict";
import {
  encodeCellInput,
  flatten,
  hexColorToChannels,
  reshape,
  tokenIsFormula,
  validateFormula,
  type CellInput,
} from "../src/cells.js";

test("encodeCellInput encodes every typed cell value into a distinct argv token", () => {
  assert.equal(encodeCellInput("hello"), "Thello");
  assert.equal(encodeCellInput(""), "T");
  assert.equal(encodeCellInput("=1+1"), "T=1+1");
  assert.equal(encodeCellInput({ text: "=1+1" }), "T=1+1");
  assert.equal(encodeCellInput(42), "N42");
  assert.equal(encodeCellInput(-1.5), "N-1.5");
  assert.equal(encodeCellInput(1e21), "N1e+21");
  assert.equal(encodeCellInput(true), "Btrue");
  assert.equal(encodeCellInput(false), "Bfalse");
  assert.equal(encodeCellInput(null), "M");
  assert.equal(encodeCellInput({ formula: "=SUM(A1;A2)" }), "F=SUM(A1;A2)");
  assert.equal(encodeCellInput({ formula: " =A1*2 " } as CellInput), "F=A1*2");
  assert.equal(tokenIsFormula("F=1+1"), true);
  assert.equal(tokenIsFormula("T=1+1"), false);
});

test("encodeCellInput rejects non-finite numbers and unknown objects", () => {
  assert.throws(() => encodeCellInput(Number.NaN), /INVALID_CELL_VALUE|finite/);
  assert.throws(() => encodeCellInput(Number.POSITIVE_INFINITY), /finite/);
  assert.throws(() => encodeCellInput({ foo: "bar" } as unknown as CellInput), /Unsupported cell value/);
  assert.throws(() => encodeCellInput({ formula: "=1", text: "x" } as unknown as CellInput), /Unsupported cell value/);
  assert.throws(() => encodeCellInput({ formula: 1 } as unknown as CellInput), /INVALID_FORMULA|must be a string/);
});

test("validateFormula trims valid formulas and checks quote/parenthesis structure", () => {
  assert.equal(validateFormula(" =SUM(A1:A3) "), "=SUM(A1:A3)");
  assert.equal(validateFormula("=IF(A1>0;\"yes\";\"no\");"), "=IF(A1>0;\"yes\";\"no\");");
  assert.equal(validateFormula("=SUM(1;2)+SUM(3;4)"), "=SUM(1;2)+SUM(3;4)");
  assert.equal(validateFormula("=\")\""), "=\")\"");
  assert.equal(validateFormula("=\"a\\\"b\""), "=\"a\\\"b\"");
  assert.equal(validateFormula("=1+"), "=1+"); // syntactically incomplete but structurally checkable by Numbers

  assert.throws(() => validateFormula("SUM(A1:A3)"), /start with "="/);
  assert.throws(() => validateFormula("="), /empty/);
  assert.throws(() => validateFormula("=SUM((1;2)"), /unbalanced parentheses/);
  assert.throws(() => validateFormula("=SUM(1;2))"), /unmatched closing/);
  assert.throws(() => validateFormula("=\"unterminated"), /unterminated string/);
  assert.throws(() => validateFormula("=1+\n2"), /control characters/);
  assert.throws(() => validateFormula("=" + "1".repeat(20_000)), /too long/);
});

test("reshape and flatten are inverses and validate shape", () => {
  const flat = [1, 2, 3, 4, 5, 6];
  const matrix = reshape(flat, 2, 3);
  assert.deepEqual(matrix, [
    [1, 2, 3],
    [4, 5, 6],
  ]);
  assert.deepEqual(flatten(matrix), flat);
  assert.throws(() => reshape(flat, 2, 2), /Expected 4 cells/);
  assert.throws(() => reshape(flat, 0, 3), /positive integers/);
});

test("hexColorToChannels converts sRGB hex to Numbers' 16-bit channel triplets", () => {
  assert.deepEqual(hexColorToChannels("#000000"), [0, 0, 0]);
  assert.deepEqual(hexColorToChannels("#FFFFFF"), [65535, 65535, 65535]);
  assert.deepEqual(hexColorToChannels("#ff0000"), [65535, 0, 0]);
  assert.deepEqual(hexColorToChannels("336699"), [0x33 * 257, 0x66 * 257, 0x99 * 257]);
  assert.throws(
    () => hexColorToChannels("#FFF"),
    (error: unknown) => (error as { code?: string }).code === "INVALID_COLOR",
  );
  assert.throws(
    () => hexColorToChannels("red"),
    (error: unknown) => (error as { code?: string }).code === "INVALID_COLOR",
  );
});
