import test from "node:test";
import assert from "node:assert/strict";
import os from "node:os";
import path from "node:path";
import { loadConfig } from "../src/config.js";

test("loadConfig parses allow-list directories, including tilde expansion", () => {
  const dirs = ["/tmp/one", "~/Numbers Files", "/tmp/two"];
  const config = loadConfig({ NUMBERS_MCP_ALLOWED_DIRS: dirs.join(path.delimiter) } as NodeJS.ProcessEnv, "/work");
  assert.deepEqual(config.allowedDirs, [
    "/tmp/one",
    path.join(os.homedir(), "Numbers Files"),
    "/tmp/two",
  ]);
  assert.equal(config.maxCells, 5_000);
  assert.equal(config.maxArgBytes, 512 * 1024);
  assert.equal(config.timeoutMs, 60_000);
  assert.equal(config.confirmationTtlMs, 300_000);
  assert.equal(config.elicitationEnabled, true);
  assert.equal(config.debug, false);
});

test("loadConfig rejects empty allow-list and out-of-range numeric options", () => {
  assert.throws(
    () => loadConfig({ NUMBERS_MCP_ALLOWED_DIRS: "" } as NodeJS.ProcessEnv),
    /contains no directories/,
  );
  assert.throws(
    () => loadConfig({ NUMBERS_MCP_ALLOWED_DIRS: "/tmp", NUMBERS_MCP_MAX_CELLS: "0" } as NodeJS.ProcessEnv),
    /NUMBERS_MCP_MAX_CELLS/,
  );
  assert.throws(
    () => loadConfig({ NUMBERS_MCP_ALLOWED_DIRS: "/tmp", NUMBERS_MCP_TIMEOUT_MS: "12.5" } as NodeJS.ProcessEnv),
    /NUMBERS_MCP_TIMEOUT_MS/,
  );
  assert.throws(
    () => loadConfig({ NUMBERS_MCP_ALLOWED_DIRS: "/tmp", NUMBERS_MCP_MAX_ARG_BYTES: "1" } as NodeJS.ProcessEnv),
    /NUMBERS_MCP_MAX_ARG_BYTES/,
  );
  assert.throws(
    () => loadConfig({ NUMBERS_MCP_ALLOWED_DIRS: "/tmp", NUMBERS_MCP_DEBUG: "maybe" } as NodeJS.ProcessEnv),
    /boolean value/,
  );
});

test("loadConfig parses explicit numeric limits and boolean switches", () => {
  const config = loadConfig(
    {
      NUMBERS_MCP_ALLOWED_DIRS: "/tmp",
      NUMBERS_MCP_MAX_CELLS: "1234",
      NUMBERS_MCP_MAX_ARG_BYTES: "65536",
      NUMBERS_MCP_TIMEOUT_MS: "15000",
      NUMBERS_MCP_CONFIRM_TTL_MS: "60000",
      NUMBERS_MCP_ELICITATION: "off",
      NUMBERS_MCP_DEBUG: "1",
    } as NodeJS.ProcessEnv,
    "/work",
  );
  assert.equal(config.maxCells, 1234);
  assert.equal(config.maxArgBytes, 65536);
  assert.equal(config.timeoutMs, 15_000);
  assert.equal(config.confirmationTtlMs, 60_000);
  assert.equal(config.elicitationEnabled, false);
  assert.equal(config.debug, true);
});
