import { execFile, type ChildProcess } from "node:child_process";
import { ToolError } from "./errors.js";

export interface AppleScriptRequest {
  /** Short operation name used only in diagnostics. */
  operation: string;
  /** Complete AppleScript source. Must be a static template built by this project. */
  script: string;
  /** Arguments passed to AppleScript's `on run argv` handler. */
  args: string[];
  timeoutMs?: number;
}

export interface AppleScriptRunner {
  run<T = unknown>(request: AppleScriptRequest): Promise<T>;
}

export interface OsascriptRunnerOptions {
  timeoutMs?: number;
  osascriptPath?: string;
  maxBuffer?: number;
  debug?: boolean;
}

const DEFAULT_MAX_BUFFER = 32 * 1024 * 1024;

/**
 * Classify an osascript failure. Custom errors raised by the bundled
 * AppleScript use "CODE|message"; macOS Automation and Numbers errors use
 * numeric AppleScript error codes.
 */
export function parseOsascriptError(stderr: string, options: { timedOut?: boolean; timeoutMs?: number } = {}): ToolError {
  if (options.timedOut) {
    return new ToolError(
      "OSASCRIPT_TIMEOUT",
      `Numbers did not respond within ${options.timeoutMs ?? "the configured"} ms. The document may be showing a dialog, or a bulk operation may be too large.`,
      {
        hint: "Check Numbers for modal dialogs, close them, and retry with a smaller range. The timeout can be raised with NUMBERS_MCP_TIMEOUT_MS.",
      },
    );
  }

  const raw = stderr.trim();
  if (!raw) {
    return new ToolError("APPLE_SCRIPT_ERROR", "osascript failed without an error message.");
  }

  const lines = raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  const lastLine = lines[lines.length - 1] ?? raw;

  // Errors raised explicitly by our AppleScript: "CODE|message (-2700)".
  const custom = /(?:execution error:\s*)?([A-Z][A-Z0-9_]{2,})\|([\s\S]*?)(?:\s+\((-?\d+)\))?\s*$/.exec(lastLine);
  if (custom) {
    return new ToolError(custom[1]!, custom[2]!.trim(), {
      details: {
        source: "numbers-mcp",
        ...(custom[3] ? { apple_error_code: Number(custom[3]) } : {}),
      },
    });
  }

  const numeric = /\((-?\d+)\)\s*$/.exec(lastLine);
  const appleCode = numeric ? Number(numeric[1]) : undefined;
  let message = lastLine
    .replace(/^.*?execution error:\s*/, "")
    .replace(/\s+\(-?\d+\)\s*$/, "")
    .trim();
  message = message.replace(/^.*? got an error:\s*/, "").trim();
  if (!message) message = raw;

  if (appleCode === -1743) {
    return new ToolError(
      "NOT_AUTHORIZED",
      "macOS denied Automation permission for the process hosting this MCP server to control Numbers.",
      {
        details: { apple_error_code: appleCode, raw_message: message },
        hint:
          "Open System Settings → Privacy & Security → Automation and allow your MCP client (Terminal, Claude, VS Code, Cursor, OpenCode, etc.) to control Numbers. Then retry the tool call.",
      },
    );
  }
  if (appleCode === -600) {
    return new ToolError("APP_NOT_RUNNING", "Numbers is not running and could not be launched.", {
      details: { apple_error_code: appleCode, raw_message: message },
    });
  }
  if (appleCode === -1728) {
    return new ToolError("APPLE_SCRIPT_ERROR", `Numbers could not find the requested object: ${message}`, {
      details: { apple_error_code: appleCode, raw_message: message },
    });
  }
  if (appleCode === -1719) {
    return new ToolError("INVALID_INDEX", `Numbers rejected an index or reference: ${message}`, {
      details: { apple_error_code: appleCode, raw_message: message },
    });
  }
  if (appleCode === -10000) {
    return new ToolError("NUMBERS_ERROR", message, {
      details: { apple_error_code: appleCode },
    });
  }
  if (/Can’t get application id|Can't get application id|Application .* isn’t running|Application .* isn't running/i.test(message)) {
    return new ToolError("NUMBERS_NOT_AVAILABLE", "Apple Numbers is not available on this Mac.", {
      details: { raw_message: message },
      hint: "Install Apple Numbers from the Mac App Store and launch it once.",
    });
  }

  return new ToolError("APPLE_SCRIPT_ERROR", message, {
    details: { ...(appleCode === undefined ? {} : { apple_error_code: appleCode }), raw_message: raw },
  });
}

export function parseJsonOutput<T>(stdout: string, operation: string): T {
  const text = stdout.trim();
  if (text === "") {
    throw new ToolError("INVALID_APPLESCRIPT_RESPONSE", `AppleScript returned no output for ${operation}.`);
  }
  try {
    return JSON.parse(text) as T;
  } catch {
    throw new ToolError("INVALID_APPLESCRIPT_RESPONSE", `AppleScript returned invalid JSON for ${operation}.`, {
      details: { preview: text.slice(0, 500) },
    });
  }
}

/**
 * Runs static AppleScript programs through /usr/bin/osascript.
 * Arguments are passed after "--" so they are never evaluated as code and do
 * not need shell quoting.
 */
export class OsascriptRunner implements AppleScriptRunner {
  private readonly timeoutMs: number;
  private readonly osascriptPath: string;
  private readonly maxBuffer: number;
  private readonly debug: boolean;

  constructor(options: OsascriptRunnerOptions = {}) {
    this.timeoutMs = options.timeoutMs ?? 60_000;
    this.osascriptPath = options.osascriptPath ?? "/usr/bin/osascript";
    this.maxBuffer = options.maxBuffer ?? DEFAULT_MAX_BUFFER;
    this.debug = options.debug ?? false;
  }

  run<T = unknown>(request: AppleScriptRequest): Promise<T> {
    const timeoutMs = request.timeoutMs ?? this.timeoutMs;
    const started = Date.now();
    return new Promise<T>((resolve, reject) => {
      let child: ChildProcess;
      try {
        child = execFile(
          this.osascriptPath,
          ["-e", request.script, "--", ...request.args],
          {
            timeout: timeoutMs,
            maxBuffer: this.maxBuffer,
            encoding: "utf8",
            env: process.env,
          },
          (error, stdout, stderr) => {
            if (this.debug) {
              console.error(
                `[numbers-mcp] ${request.operation} finished in ${Date.now() - started} ms${error ? " with error" : ""}`,
              );
            }
            if (error) {
              const timedOut = Boolean((error as NodeJS.ErrnoException & { killed?: boolean }).killed);
              if ((error as NodeJS.ErrnoException).code === "ENOENT") {
                reject(
                  new ToolError("OSASCRIPT_NOT_FOUND", `Cannot execute osascript at ${this.osascriptPath}.`),
                );
                return;
              }
              if ((error as NodeJS.ErrnoException).code === "ERR_CHILD_PROCESS_STDIO_MAXBUFFER") {
                reject(
                  new ToolError(
                    "RESPONSE_TOO_LARGE",
                    "Numbers returned more data than the MCP server can safely buffer.",
                    { hint: "Request a smaller range." },
                  ),
                );
                return;
              }
              reject(parseOsascriptError(String(stderr ?? ""), { timedOut, timeoutMs }));
              return;
            }
            try {
              resolve(parseJsonOutput<T>(String(stdout ?? ""), request.operation));
            } catch (parseError) {
              reject(parseError);
            }
          },
        );
      } catch (spawnError) {
        reject(new ToolError("OSASCRIPT_NOT_FOUND", (spawnError as Error).message));
        return;
      }
      // Errors are surfaced through the callback; this listener prevents an
      // unhandled 'error' event if the executable disappears mid-run.
      child.on("error", () => undefined);
    });
  }
}
