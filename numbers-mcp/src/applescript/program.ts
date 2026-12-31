import { APPLESCRIPT_PRELUDE } from "./prelude.js";

export interface AppleScriptProgram {
  /** Complete static AppleScript source. */
  script: string;
  /** Arguments passed to the script's `on run argv` handler. */
  args: string[];
}

/** Wrap a static `on run argv ... end run` body with shared helper handlers. */
export function buildProgram(runBody: string): string {
  return `${APPLESCRIPT_PRELUDE}\n${runBody}\n`;
}
