import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { ToolError } from "./errors.js";

const execFileAsync = promisify(execFile);

/**
 * Hands a CSV/XLSX file to Numbers through LaunchServices.
 *
 * Numbers' AppleScript `open` command can raise an interactive sheet when
 * importing a spreadsheet (observed on Numbers 16), whereas a LaunchServices
 * open event with bundle id com.apple.Numbers imports the file directly into a
 * new document. Everything after the hand-off (discovery, structure, editing)
 * is done through AppleScript again.
 */
export interface SpreadsheetOpener {
  open(path: string): Promise<void>;
}

export class LaunchServicesOpener implements SpreadsheetOpener {
  private readonly bundleId: string;
  private readonly timeoutMs: number;

  constructor(options: { bundleId?: string; timeoutMs?: number } = {}) {
    this.bundleId = options.bundleId ?? "com.apple.Numbers";
    this.timeoutMs = options.timeoutMs ?? 60_000;
  }

  async open(filePath: string): Promise<void> {
    try {
      await execFileAsync("/usr/bin/open", ["-b", this.bundleId, filePath], {
        timeout: this.timeoutMs,
        encoding: "utf8",
        maxBuffer: 1024 * 1024,
      });
    } catch (error) {
      const err = error as NodeJS.ErrnoException & { killed?: boolean; stderr?: string };
      const timedOut = Boolean(err.killed);
      const detail = String(err.stderr ?? err.message ?? "").trim();
      throw new ToolError(
        timedOut ? "IMPORT_TIMEOUT" : "IMPORT_OPEN_FAILED",
        timedOut
          ? `LaunchServices did not hand the file to Numbers within ${this.timeoutMs} ms.`
          : `Could not ask Numbers to open the import file: ${detail || "unknown error"}`,
        {
          details: { path: filePath, bundle_id: this.bundleId },
          hint: timedOut
            ? "Check Numbers for a modal dialog, then retry the import."
            : "Make sure Apple Numbers is installed and can be launched, then retry.",
        },
      );
    }
  }
}
