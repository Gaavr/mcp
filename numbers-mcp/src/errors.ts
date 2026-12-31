export interface ToolErrorOptions {
  details?: Record<string, unknown>;
  hint?: string;
}

/**
 * Error that is safe and useful to return to an MCP client.
 * Codes are stable SCREAMING_SNAKE_CASE identifiers.
 */
export class ToolError extends Error {
  readonly code: string;
  readonly details?: Record<string, unknown>;
  readonly hint?: string;

  constructor(code: string, message: string, options: ToolErrorOptions = {}) {
    super(message);
    this.name = "ToolError";
    this.code = code;
    if (options.details !== undefined) this.details = options.details;
    if (options.hint !== undefined) this.hint = options.hint;
  }

  toJSON(): { code: string; message: string; details?: Record<string, unknown>; hint?: string } {
    return {
      code: this.code,
      message: this.message,
      ...(this.details === undefined ? {} : { details: this.details }),
      ...(this.hint === undefined ? {} : { hint: this.hint }),
    };
  }
}

export function isToolError(error: unknown): error is ToolError {
  return error instanceof ToolError;
}

export function toToolError(error: unknown): ToolError {
  if (error instanceof ToolError) return error;

  if (error instanceof Error) {
    const withCode = error as Error & { code?: unknown };
    if (typeof withCode.code === "string" && /^[A-Z][A-Z0-9_]+$/.test(withCode.code)) {
      return new ToolError(withCode.code, error.message);
    }
    return new ToolError("INTERNAL_ERROR", error.message || "Unexpected error");
  }

  return new ToolError("INTERNAL_ERROR", typeof error === "string" ? error : "Unexpected error");
}
