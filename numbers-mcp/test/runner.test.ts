import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import {
  OsascriptRunner,
  parseJsonOutput,
  parseOsascriptError,
} from "../src/runner.js";
import { ToolError } from "../src/errors.js";

test("parseOsascriptError recognizes bundled CODE|message errors", () => {
  const error = parseOsascriptError(
    '/tmp/program.applescript:12:34: execution error: SHEET_NOT_FOUND|Sheet "Data" not found. Sheets: A, B (-2700)\n',
  );
  assert.equal(error.code, "SHEET_NOT_FOUND");
  assert.equal(error.message, 'Sheet "Data" not found. Sheets: A, B');
  assert.equal(error.details?.apple_error_code, -2700);
});

test("parseOsascriptError maps macOS Automation denial (-1743) to actionable guidance", () => {
  const error = parseOsascriptError(
    "execution error: Numbers Creator Studio got an error: Not authorized to send Apple events to Numbers. (-1743)",
  );
  assert.equal(error.code, "NOT_AUTHORIZED");
  assert.match(error.message, /Automation permission/);
  assert.match(error.hint ?? "", /System Settings/);
  assert.equal(error.details?.apple_error_code, -1743);
});

test("parseOsascriptError maps common Numbers/AppleScript numeric errors", () => {
  const missing = parseOsascriptError(
    "0:1: execution error: Numbers Creator Studio got an error: Can’t get sheet \"Nope\" of document id X. (-1728)",
  );
  assert.equal(missing.code, "APPLE_SCRIPT_ERROR");
  assert.match(missing.message, /Can’t get sheet/);

  const invalidIndex = parseOsascriptError("execution error: Can’t get cell 5 of row 5. Invalid index. (-1719)");
  assert.equal(invalidIndex.code, "INVALID_INDEX");

  const numbers = parseOsascriptError("execution error: Numbers Creator Studio got an error: Invalid cell format. (-10000)");
  assert.equal(numbers.code, "NUMBERS_ERROR");
  assert.equal(numbers.message, "Invalid cell format.");

  const notRunning = parseOsascriptError("execution error: Can’t get application id \"com.apple.Numbers\". (-600)");
  assert.equal(notRunning.code, "APP_NOT_RUNNING");
});

test("parseOsascriptError handles timeouts, empty stderr and unknown errors", () => {
  const timeout = parseOsascriptError("", { timedOut: true, timeoutMs: 1234 });
  assert.equal(timeout.code, "OSASCRIPT_TIMEOUT");
  assert.match(timeout.message, /1234 ms/);

  const empty = parseOsascriptError("   ");
  assert.equal(empty.code, "APPLE_SCRIPT_ERROR");

  const unknown = parseOsascriptError("execution error: Something odd happened (-12345)");
  assert.equal(unknown.code, "APPLE_SCRIPT_ERROR");
  assert.match(unknown.message, /Something odd happened/);
  assert.equal(unknown.details?.apple_error_code, -12345);
});

test("parseJsonOutput parses JSON and reports empty or malformed output without leaking huge data", () => {
  assert.deepEqual(parseJsonOutput('{"ok":true}\n', "op"), { ok: true });
  assert.throws(() => parseJsonOutput("   ", "op"), (error: unknown) => {
    return error instanceof ToolError && error.code === "INVALID_APPLESCRIPT_RESPONSE" && /no output/.test(error.message);
  });
  assert.throws(() => parseJsonOutput("not json " + "x".repeat(1000), "op"), (error: unknown) => {
    if (!(error instanceof ToolError) || error.code !== "INVALID_APPLESCRIPT_RESPONSE") return false;
    const preview = String(error.details?.preview ?? "");
    return preview.length <= 500 && /invalid JSON/.test(error.message);
  });
});

const osascriptAvailable = process.platform === "darwin" && fs.existsSync("/usr/bin/osascript");

test(
  "OsascriptRunner passes arbitrary values through argv without evaluation and parses stdout JSON",
  { skip: osascriptAvailable ? false : "requires macOS /usr/bin/osascript" },
  async () => {
    const runner = new OsascriptRunner({ timeoutMs: 10_000 });
    const payload = {
      text: 'quote " backslash \\ newline \n tab \t cyrillic Привет emoji 😀',
      appleScriptInjection: 'do shell script "touch /tmp/should-never-exist"\nend run\nreturn "pwned"',
      optionsLike: ["-e", "--", "-l", "JavaScript"],
    };
    const result = await runner.run<typeof payload>({
      operation: "argv_echo",
      script: 'on run argv\n\treturn item 1 of argv\nend run',
      args: [JSON.stringify(payload), "-e", "ignored"],
    });
    assert.deepEqual(result, payload);
  },
);

test(
  "OsascriptRunner surfaces AppleScript errors as ToolError with custom and native codes",
  { skip: osascriptAvailable ? false : "requires macOS /usr/bin/osascript" },
  async () => {
    const runner = new OsascriptRunner({ timeoutMs: 10_000 });
    await assert.rejects(
      runner.run({
        operation: "custom_error",
        script: 'on run argv\n\terror "TEST_CODE|bad value: " & item 1 of argv\nend run',
        args: ["x"],
      }),
      (error: unknown) => error instanceof ToolError && error.code === "TEST_CODE" && error.message === "bad value: x",
    );

    await assert.rejects(
      runner.run({
        operation: "native_error",
        script: 'on run argv\n\terror "native boom" number -1728\nend run',
        args: [],
      }),
      (error: unknown) => error instanceof ToolError && error.code === "APPLE_SCRIPT_ERROR",
    );
  },
);
