import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { PathPolicy } from "../src/paths.js";

function makeSandbox(t: { after(fn: () => void): void }): {
  root: string;
  allowed: string;
  outside: string;
  policy: PathPolicy;
} {
  const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "numbers-mcp-paths-")));
  const allowed = path.join(root, "allowed");
  const outside = path.join(root, "outside");
  fs.mkdirSync(allowed);
  fs.mkdirSync(outside);
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  return { root, allowed, outside, policy: new PathPolicy([allowed]) };
}

test("PathPolicy resolves existing files and rejects directories or missing paths", (t) => {
  const { allowed, policy } = makeSandbox(t);
  const file = path.join(allowed, "book.numbers");
  fs.writeFileSync(file, "test");
  const resolved = policy.resolveForRead(file, { expectKind: "file", extensions: [".numbers"] });
  assert.equal(resolved.path, file);
  assert.equal(resolved.kind, "file");
  assert.equal(resolved.size, 4);

  assert.throws(
    () => policy.resolveForRead(allowed, { expectKind: "file" }),
    (error: unknown) => (error as { code?: string }).code === "INVALID_PATH_KIND",
  );
  assert.throws(
    () => policy.resolveForRead(path.join(allowed, "missing.numbers")),
    (error: unknown) => (error as { code?: string }).code === "FILE_NOT_FOUND",
  );
  fs.writeFileSync(path.join(allowed, "book.xlsx"), "x");
  assert.throws(
    () => policy.resolveForRead(path.join(allowed, "book.xlsx"), { extensions: [".numbers"] }),
    (error: unknown) => (error as { code?: string }).code === "INVALID_EXTENSION",
  );
  assert.equal(policy.resolveForRead(path.join(allowed, "book.xlsx"), { extensions: [".xlsx", ".csv"] }).kind, "file");
});

test("PathPolicy blocks path traversal, absolute outside paths, and symlink escapes", (t) => {
  const { allowed, outside, policy } = makeSandbox(t);
  const outsideFile = path.join(outside, "secret.numbers");
  fs.writeFileSync(outsideFile, "secret");
  fs.symlinkSync(outsideFile, path.join(allowed, "link.numbers"));
  fs.symlinkSync(outside, path.join(allowed, "linkdir"));

  for (const target of [
    outsideFile,
    path.join(allowed, "..", "outside", "secret.numbers"),
    path.join(allowed, "link.numbers"),
    path.join(allowed, "linkdir", "secret.numbers"),
  ]) {
    assert.throws(
      () => policy.resolveForRead(target),
      (error: unknown) => (error as { code?: string }).code === "PATH_NOT_ALLOWED",
      `expected ${target} to be rejected`,
    );
  }

  // A symlink to another location inside the allowed directory is fine and is resolved.
  const insideTarget = path.join(allowed, "real.csv");
  fs.writeFileSync(insideTarget, "a,b");
  fs.symlinkSync(insideTarget, path.join(allowed, "alias.csv"));
  assert.equal(policy.resolveForRead(path.join(allowed, "alias.csv")).path, insideTarget);

  // A new file below a symlinked parent that leaves the allowed root is rejected too.
  assert.throws(
    () => policy.resolveForWrite(path.join(allowed, "linkdir", "new.numbers")),
    (error: unknown) => (error as { code?: string }).code === "PATH_NOT_ALLOWED",
  );
});

test("PathPolicy resolveForWrite describes new and existing targets without creating anything", (t) => {
  const { allowed, policy } = makeSandbox(t);
  const nested = path.join(allowed, "new", "deep", "book");
  const target = policy.resolveForWrite(nested, { extension: ".numbers", appendExtensionIfMissing: true });
  assert.equal(target.path, `${nested}.numbers`);
  assert.equal(target.exists, false);
  assert.equal(fs.existsSync(path.join(allowed, "new")), false, "resolveForWrite must not create directories");

  policy.ensureParentDirectory(target.path);
  assert.equal(fs.statSync(path.join(allowed, "new", "deep")).isDirectory(), true);

  fs.writeFileSync(target.path, "existing");
  const existing = policy.resolveForWrite(target.path, { extensions: [".numbers"] });
  assert.equal(existing.exists, true);
  assert.equal(existing.existingKind, "file");
  assert.equal(existing.path, target.path);

  const asDir = path.join(allowed, "folder.csv");
  fs.mkdirSync(asDir);
  const existingDir = policy.resolveForWrite(asDir, { extensions: [".csv"] });
  assert.equal(existingDir.exists, true);
  assert.equal(existingDir.existingKind, "directory");
});

test("PathPolicy refuses unsafe targets and invalid extensions", (t) => {
  const { allowed, outside, policy } = makeSandbox(t);
  const outsideExisting = path.join(outside, "existing.numbers");
  fs.writeFileSync(outsideExisting, "secret");
  fs.symlinkSync(outsideExisting, path.join(allowed, "escape.numbers"));
  fs.symlinkSync(path.join(allowed, "does-not-exist"), path.join(allowed, "dangling.numbers"));

  assert.throws(
    () => policy.resolveForWrite(outsideExisting, { extensions: [".numbers"] }),
    (error: unknown) => (error as { code?: string }).code === "PATH_NOT_ALLOWED",
  );
  assert.throws(
    () => policy.resolveForWrite(path.join(allowed, "escape.numbers"), { extensions: [".numbers"] }),
    (error: unknown) => (error as { code?: string }).code === "PATH_NOT_ALLOWED",
  );
  assert.throws(
    () => policy.resolveForWrite(path.join(allowed, "dangling.numbers"), { extensions: [".numbers"] }),
    (error: unknown) => (error as { code?: string }).code === "INVALID_PATH",
  );
  assert.throws(
    () => policy.resolveForWrite(allowed, { allowAllowedRoot: false }),
    (error: unknown) => (error as { code?: string }).code === "INVALID_PATH",
  );
  assert.throws(
    () => policy.resolveForWrite(path.join(allowed, "sheet.xlsx"), { extensions: [".csv"] }),
    (error: unknown) => (error as { code?: string }).code === "INVALID_EXTENSION",
  );
  assert.throws(
    () => policy.resolveForWrite(path.join(allowed, "noext"), { extensions: [".csv"] }),
    (error: unknown) => (error as { code?: string }).code === "INVALID_EXTENSION",
  );
  assert.throws(() => policy.resolveForWrite("   "), (error: unknown) => (error as { code?: string }).code === "INVALID_PATH");
  assert.throws(() => policy.resolveForWrite("bad\0name.csv"), (error: unknown) => (error as { code?: string }).code === "INVALID_PATH");
});

test("PathPolicy expands tilde and accepts explicit allow-lists only", (t) => {
  const { allowed, policy } = makeSandbox(t);
  assert.equal(new PathPolicy([allowed]).roots[0], allowed);
  assert.throws(() => new PathPolicy([]), (error: unknown) => (error as { code?: string }).code === "CONFIG_ERROR");
  assert.throws(
    () => new PathPolicy([path.join(allowed, "does-not-exist")]),
    (error: unknown) => (error as { code?: string }).code === "CONFIG_ERROR",
  );
  const file = path.join(allowed, "file.numbers");
  fs.writeFileSync(file, "x");
  assert.throws(
    () => new PathPolicy([file]),
    (error: unknown) => (error as { code?: string }).code === "CONFIG_ERROR",
  );
  // ~ expansion: the home directory itself is accepted as an allow-list root.
  assert.equal(new PathPolicy(["~/"]).roots[0], fs.realpathSync(os.homedir()));
});
