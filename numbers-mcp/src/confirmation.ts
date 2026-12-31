import { createHash, randomBytes } from "node:crypto";
import { ToolError } from "./errors.js";

export interface ConfirmationTicket {
  token: string;
  expires_at: string;
  expires_in_seconds: number;
}

export type ConsumeResult =
  | { ok: true }
  | { ok: false; reason: "unknown" | "expired" | "used" | "mismatch"; message: string };

interface ConfirmationRecord {
  tool: string;
  argsHash: string;
  expiresAt: number;
  usedAt?: number;
}

/** Deterministic JSON with sorted object keys, ignoring undefined object values. */
export function canonicalJson(value: unknown): string {
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value);
  }
  if (Array.isArray(value)) {
    return `[${value.map((item) => (item === undefined ? "null" : canonicalJson(item))).join(",")}]`;
  }
  const entries = Object.entries(value as Record<string, unknown>)
    .filter(([, v]) => v !== undefined)
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return `{${entries.map(([key, item]) => `${JSON.stringify(key)}:${canonicalJson(item)}`).join(",")}}`;
}

/** Hash the effective tool arguments (confirmation token field excluded). */
export function hashToolArgs(args: Record<string, unknown>): string {
  const copy: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(args)) {
    if (key === "confirm_token") continue;
    copy[key] = value;
  }
  return createHash("sha256").update(canonicalJson(copy)).digest("hex");
}

interface ConfirmationManagerOptions {
  ttlMs?: number;
  now?: () => number;
  maxTokens?: number;
}

/**
 * Short-lived, single-use confirmation tokens. They bind a destructive action
 * to the exact tool name and effective arguments, so a caller cannot obtain a
 * token for a harmless preview and reuse it for different arguments.
 */
export class ConfirmationManager {
  private readonly records = new Map<string, ConfirmationRecord>();
  private readonly ttlMs: number;
  private readonly now: () => number;
  private readonly maxTokens: number;

  constructor(options: ConfirmationManagerOptions = {}) {
    this.ttlMs = options.ttlMs ?? 300_000;
    this.now = options.now ?? Date.now;
    this.maxTokens = options.maxTokens ?? 500;
  }

  private cleanupUsed(): void {
    const now = this.now();
    for (const [token, record] of this.records) {
      if (record.usedAt !== undefined && now - record.usedAt > 60_000) {
        this.records.delete(token);
      }
    }
  }

  issue(
    tool: string,
    argsHash: string,
    preview: Record<string, unknown> = {},
  ): ConfirmationTicket & { preview: Record<string, unknown> } {
    this.cleanupUsed();
    while (this.records.size >= this.maxTokens) {
      const oldest = this.records.keys().next();
      if (oldest.done) break;
      this.records.delete(oldest.value);
    }
    const token = `numconf_${randomBytes(18).toString("base64url")}`;
    const expiresAt = this.now() + this.ttlMs;
    this.records.set(token, { tool, argsHash, expiresAt });
    return {
      token,
      expires_at: new Date(expiresAt).toISOString(),
      expires_in_seconds: Math.ceil(this.ttlMs / 1000),
      preview,
    };
  }

  consume(tool: string, argsHash: string, token: string): ConsumeResult {
    this.cleanupUsed();
    const record = this.records.get(token);
    if (!record) {
      return {
        ok: false,
        reason: "unknown",
        message: "Confirmation token is unknown, expired, or was issued by a previous server process.",
      };
    }
    if (record.usedAt !== undefined) {
      return { ok: false, reason: "used", message: "Confirmation token has already been used." };
    }
    if (record.expiresAt <= this.now()) {
      this.records.delete(token);
      return { ok: false, reason: "expired", message: "Confirmation token has expired. Request a new preview." };
    }
    if (record.tool !== tool || record.argsHash !== argsHash) {
      return {
        ok: false,
        reason: "mismatch",
        message:
          "Confirmation token was issued for a different operation or different arguments. Repeat the preview call with the exact same arguments, then add the new token.",
      };
    }
    record.usedAt = this.now();
    return { ok: true };
  }
}

/** Convert an invalid confirmation result into the standard tool error. */
export function confirmationError(result: Extract<ConsumeResult, { ok: false }>): ToolError {
  return new ToolError("CONFIRMATION_INVALID", result.message, {
    details: { reason: result.reason },
    hint: "Call the destructive tool again without confirm_token to receive a fresh preview and confirmation mechanism.",
  });
}
