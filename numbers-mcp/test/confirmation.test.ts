import test from "node:test";
import assert from "node:assert/strict";
import {
  ConfirmationManager,
  canonicalJson,
  confirmationError,
  hashToolArgs,
} from "../src/confirmation.js";

test("canonicalJson sorts object keys recursively and omits undefined values", () => {
  assert.equal(canonicalJson({ b: 1, a: 2 }), '{"a":2,"b":1}');
  assert.equal(canonicalJson({ z: undefined, a: [3, { y: true, x: null }] }), '{"a":[3,{"x":null,"y":true}]}');
  assert.equal(canonicalJson({ a: undefined, b: 1 }), canonicalJson({ b: 1 }));
});

test("hashToolArgs ignores confirm_token and is stable across key order", () => {
  const a = hashToolArgs({ sheet: "Data", count: 2, confirm_token: "numconf_abc" });
  const b = hashToolArgs({ count: 2, sheet: "Data" });
  const c = hashToolArgs({ count: 3, sheet: "Data" });
  assert.equal(a, b);
  assert.notEqual(a, c);
  assert.match(a, /^[0-9a-f]{64}$/);
});

test("ConfirmationManager issues short-lived tokens bound to tool and exact arguments", () => {
  let now = 1_000;
  const manager = new ConfirmationManager({ ttlMs: 100, now: () => now });
  const preview = { action: "delete_sheet", sheet: "Data" };
  const ticket = manager.issue("numbers_delete_sheet", "hash-a", preview);
  assert.match(ticket.token, /^numconf_[A-Za-z0-9_-]+$/);
  assert.equal(ticket.preview, preview);
  assert.equal(ticket.expires_in_seconds, 1);
  assert.equal(ticket.expires_at, new Date(1_100).toISOString());

  // Wrong tool or arguments do not consume the token.
  assert.deepEqual(manager.consume("numbers_remove_rows", "hash-a", ticket.token), {
    ok: false,
    reason: "mismatch",
    message: "Confirmation token was issued for a different operation or different arguments. Repeat the preview call with the exact same arguments, then add the new token.",
  });
  const mismatch = manager.consume("numbers_delete_sheet", "hash-b", ticket.token);
  assert.equal(mismatch.ok, false);
  if (!mismatch.ok) assert.equal(mismatch.reason, "mismatch");

  // Correct use succeeds exactly once.
  assert.deepEqual(manager.consume("numbers_delete_sheet", "hash-a", ticket.token), { ok: true });
  const reused = manager.consume("numbers_delete_sheet", "hash-a", ticket.token);
  assert.equal(reused.ok, false);
  if (!reused.ok) assert.equal(reused.reason, "used");
});

test("ConfirmationManager expires tokens and reports unknown tokens", () => {
  let now = 5_000;
  const manager = new ConfirmationManager({ ttlMs: 100, now: () => now });
  const ticket = manager.issue("tool", "hash");
  now = 5_100;
  const expired = manager.consume("tool", "hash", ticket.token);
  assert.equal(expired.ok, false);
  if (!expired.ok) assert.equal(expired.reason, "expired");

  const unknown = manager.consume("tool", "hash", "numconf_not-issued");
  assert.equal(unknown.ok, false);
  if (!unknown.ok) assert.equal(unknown.reason, "unknown");
});

test("ConfirmationManager evicts old entries when maxTokens is reached", () => {
  let now = 1;
  const manager = new ConfirmationManager({ ttlMs: 10_000, now: () => now, maxTokens: 2 });
  const first = manager.issue("tool", "a");
  now += 1;
  const second = manager.issue("tool", "b");
  now += 1;
  const third = manager.issue("tool", "c");
  const firstResult = manager.consume("tool", "a", first.token);
  assert.equal(firstResult.ok, false);
  if (!firstResult.ok) assert.equal(firstResult.reason, "unknown");
  assert.deepEqual(manager.consume("tool", "b", second.token), { ok: true });
  assert.deepEqual(manager.consume("tool", "c", third.token), { ok: true });
});

test("confirmationError produces a CONFIRMATION_INVALID ToolError with guidance", () => {
  const error = confirmationError({ ok: false, reason: "used", message: "already used" });
  assert.equal(error.code, "CONFIRMATION_INVALID");
  assert.equal(error.message, "already used");
  assert.deepEqual(error.details, { reason: "used" });
  assert.match(error.hint ?? "", /fresh preview/);
});
