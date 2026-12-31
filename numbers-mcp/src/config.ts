import fs from "node:fs";
import os from "node:os";
import path from "node:path";

function expandLeadingTilde(input: string): string {
  if (input === "~") return os.homedir();
  if (input.startsWith("~/")) return path.join(os.homedir(), input.slice(2));
  return input;
}

export interface ServerConfig {
  allowedDirs: string[];
  maxCells: number;
  /** Maximum total UTF-8 bytes of cell tokens passed in one osascript argv. */
  maxArgBytes: number;
  timeoutMs: number;
  confirmationTtlMs: number;
  elicitationEnabled: boolean;
  debug: boolean;
}

function parseInteger(raw: string | undefined, fallback: number, min: number, max: number, name: string): number {
  if (raw === undefined || raw.trim() === "") return fallback;
  const value = Number(raw);
  if (!Number.isFinite(value) || !Number.isInteger(value) || value < min || value > max) {
    throw new Error(`${name} must be an integer between ${min} and ${max} (received "${raw}").`);
  }
  return value;
}

function parseBoolean(raw: string | undefined, fallback: boolean): boolean {
  if (raw === undefined || raw.trim() === "") return fallback;
  const normalized = raw.trim().toLowerCase();
  if (["1", "true", "yes", "on"].includes(normalized)) return true;
  if (["0", "false", "no", "off"].includes(normalized)) return false;
  throw new Error(`Expected a boolean value (1/0, true/false), received "${raw}".`);
}

/** Built-in roots used when NUMBERS_MCP_ALLOWED_DIRS is not set. */
export function defaultAllowedDirs(): string[] {
  const candidates = [
    path.join(os.homedir(), "Documents"),
    path.join(os.homedir(), "Desktop"),
    path.join(os.homedir(), "Downloads"),
  ];
  const existing = candidates.filter((candidate) => {
    try {
      return fs.statSync(candidate).isDirectory();
    } catch {
      return false;
    }
  });
  return existing.length > 0 ? existing : [process.cwd()];
}

export function loadConfig(env: NodeJS.ProcessEnv = process.env, cwd: string = process.cwd()): ServerConfig {
  const rawDirs = env.NUMBERS_MCP_ALLOWED_DIRS;
  let allowedDirs: string[];
  if (rawDirs === undefined) {
    allowedDirs = defaultAllowedDirs();
  } else {
    allowedDirs = rawDirs
      .split(path.delimiter)
      .map((entry) => entry.trim())
      .filter((entry) => entry.length > 0);
    if (allowedDirs.length === 0) {
      throw new Error("NUMBERS_MCP_ALLOWED_DIRS was set but contains no directories.");
    }
  }

  return {
    allowedDirs: allowedDirs.map((entry) => path.resolve(cwd, expandLeadingTilde(entry))),
    maxCells: parseInteger(env.NUMBERS_MCP_MAX_CELLS, 5_000, 1, 50_000, "NUMBERS_MCP_MAX_CELLS"),
    maxArgBytes: parseInteger(
      env.NUMBERS_MCP_MAX_ARG_BYTES,
      512 * 1024,
      16 * 1024,
      4 * 1024 * 1024,
      "NUMBERS_MCP_MAX_ARG_BYTES",
    ),
    timeoutMs: parseInteger(env.NUMBERS_MCP_TIMEOUT_MS, 60_000, 1_000, 600_000, "NUMBERS_MCP_TIMEOUT_MS"),
    confirmationTtlMs: parseInteger(
      env.NUMBERS_MCP_CONFIRM_TTL_MS,
      300_000,
      10_000,
      3_600_000,
      "NUMBERS_MCP_CONFIRM_TTL_MS",
    ),
    elicitationEnabled: parseBoolean(env.NUMBERS_MCP_ELICITATION, true),
    debug: parseBoolean(env.NUMBERS_MCP_DEBUG, false),
  };
}
