import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { ToolError } from "./errors.js";

export type PathKind = "file" | "directory";

export interface ResolvedReadPath {
  /** Canonical absolute path (symlinks resolved). */
  path: string;
  kind: PathKind;
  size: number;
}

export interface ResolvedWritePath {
  /**
   * Canonical absolute target. If the target does not exist yet, its deepest
   * existing ancestor is canonicalized and the remaining components appended.
   */
  path: string;
  exists: boolean;
  existingKind?: PathKind;
  isAllowedRoot: boolean;
}

export function expandHome(input: string): string {
  if (input === "~") return os.homedir();
  if (input.startsWith("~/")) return path.join(os.homedir(), input.slice(2));
  return input;
}

function isWithin(root: string, candidate: string): boolean {
  const rel = path.relative(root, candidate);
  return rel === "" || (!rel.startsWith(`..${path.sep}`) && rel !== ".." && !path.isAbsolute(rel));
}

function canonicalizeMissing(absPath: string): string {
  const suffix: string[] = [];
  let current = absPath;
  // Walk up to the deepest existing ancestor. realpath on that ancestor resolves
  // symlinks (e.g. /var -> /private/var on macOS) before appending safe names.
  for (;;) {
    try {
      const realAncestor = fs.realpathSync(current);
      return path.join(realAncestor, ...suffix.reverse());
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code !== "ENOENT") {
        throw new ToolError("INVALID_PATH", `Cannot resolve path "${absPath}": ${(error as Error).message}`);
      }
      const parent = path.dirname(current);
      if (parent === current) {
        throw new ToolError("INVALID_PATH", `Cannot resolve path "${absPath}".`);
      }
      suffix.push(path.basename(current));
      current = parent;
    }
  }
}

function statKind(absPath: string): { kind: PathKind; size: number } | null {
  let lst: fs.Stats;
  try {
    lst = fs.lstatSync(absPath);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw new ToolError("INVALID_PATH", `Cannot inspect path "${absPath}": ${(error as Error).message}`);
  }
  try {
    const real = fs.realpathSync(absPath);
    const st = fs.statSync(real);
    if (st.isFile()) return { kind: "file", size: st.size };
    if (st.isDirectory()) return { kind: "directory", size: 0 };
    if (lst.isSymbolicLink()) {
      throw new ToolError("INVALID_PATH", `Path "${absPath}" is a symlink to an unsupported file type.`);
    }
    return null;
  } catch (error) {
    if (error instanceof ToolError) throw error;
    throw new ToolError(
      "INVALID_PATH",
      `Path "${absPath}" is not accessible (it may be a broken symlink): ${(error as Error).message}`,
    );
  }
}

/**
 * Restricts every file operation to an explicit allow-list of directories.
 * Symlinks are resolved before checking, so a link inside an allowed directory
 * cannot be used to read or overwrite files outside it.
 */
export class PathPolicy {
  readonly roots: string[];
  private readonly cwd: string;

  constructor(allowedDirs: readonly string[], cwd: string = process.cwd()) {
    this.cwd = cwd;
    if (allowedDirs.length === 0) {
      throw new ToolError(
        "CONFIG_ERROR",
        "No allowed directories are configured. Set NUMBERS_MCP_ALLOWED_DIRS to existing directories separated by ':'.",
      );
    }
    const roots = new Set<string>();
    for (const raw of allowedDirs) {
      if (!raw.trim()) continue;
      const abs = path.resolve(this.cwd, expandHome(raw.trim()));
      let real: string;
      try {
        real = fs.realpathSync(abs);
      } catch (error) {
        throw new ToolError(
          "CONFIG_ERROR",
          `Allowed directory "${abs}" does not exist or cannot be resolved: ${(error as Error).message}`,
        );
      }
      let st: fs.Stats;
      try {
        st = fs.statSync(real);
      } catch (error) {
        throw new ToolError("CONFIG_ERROR", `Cannot inspect allowed directory "${abs}": ${(error as Error).message}`);
      }
      if (!st.isDirectory()) {
        throw new ToolError("CONFIG_ERROR", `Allowed path "${abs}" is not a directory.`);
      }
      roots.add(real);
    }
    if (roots.size === 0) {
      throw new ToolError("CONFIG_ERROR", "No usable allowed directories were configured.");
    }
    this.roots = [...roots];
  }

  private absolute(input: string): string {
    if (typeof input !== "string" || input.trim() === "") {
      throw new ToolError("INVALID_PATH", "Path must be a non-empty string.");
    }
    if (input.includes("\0")) {
      throw new ToolError("INVALID_PATH", "Path must not contain NUL bytes.");
    }
    const expanded = expandHome(input.trim());
    return path.resolve(this.cwd, expanded);
  }

  private assertInside(canonical: string, original: string): void {
    if (!this.roots.some((root) => isWithin(root, canonical))) {
      throw new ToolError(
        "PATH_NOT_ALLOWED",
        `Path "${original}" resolves outside the allowed directories.`,
        {
          details: {
            resolved_path: canonical,
            allowed_directories: this.roots,
          },
          hint:
            "Add the directory to NUMBERS_MCP_ALLOWED_DIRS (colon-separated) in the MCP server configuration and restart the server.",
        },
      );
    }
  }

  private checkExtension(
    candidate: string,
    extensions: readonly string[] | undefined,
    appendIfMissing: boolean,
    original: string,
  ): string {
    if (!extensions || extensions.length === 0) return candidate;
    const normalized = extensions.map((ext) => (ext.startsWith(".") ? ext.toLowerCase() : `.${ext.toLowerCase()}`));
    const currentExt = path.extname(candidate);
    if (currentExt === "") {
      if (appendIfMissing && normalized.length === 1) return `${candidate}${normalized[0]}`;
      throw new ToolError(
        "INVALID_EXTENSION",
        `Path "${original}" must have one of these extensions: ${normalized.join(", ")}.`,
      );
    }
    if (!normalized.includes(currentExt.toLowerCase())) {
      throw new ToolError(
        "INVALID_EXTENSION",
        `Path "${original}" has extension "${currentExt}"; expected one of: ${normalized.join(", ")}.`,
      );
    }
    return candidate;
  }

  /** Resolve a path that must already exist and satisfy the allow-list. */
  resolveForRead(
    input: string,
    options: { extension?: string; expectKind?: PathKind; extensions?: readonly string[] } = {},
  ): ResolvedReadPath {
    const abs = this.absolute(input);
    let real: string;
    try {
      real = fs.realpathSync(abs);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code === "ENOENT") {
        throw new ToolError("FILE_NOT_FOUND", `File or directory not found: "${input}".`);
      }
      throw new ToolError("INVALID_PATH", `Cannot resolve path "${input}": ${(error as Error).message}`);
    }
    this.assertInside(real, input);
    const info = statKind(real);
    if (!info) {
      throw new ToolError("INVALID_PATH", `Path "${input}" is neither a regular file nor a directory.`);
    }
    if (options.expectKind && info.kind !== options.expectKind) {
      throw new ToolError(
        "INVALID_PATH_KIND",
        `Path "${input}" is a ${info.kind}, expected a ${options.expectKind}.`,
      );
    }
    const allowedExts = options.extensions ?? (options.extension ? [options.extension] : undefined);
    if (allowedExts) {
      const lower = real.toLowerCase();
      if (!allowedExts.some((ext) => lower.endsWith(ext.toLowerCase()))) {
        throw new ToolError(
          "INVALID_EXTENSION",
          `Path "${input}" must have one of these extensions: ${allowedExts.join(", ")}.`,
        );
      }
    }
    return { path: real, kind: info.kind, size: info.size };
  }

  /**
   * Resolve a target that may or may not exist yet. Does not create anything.
   * The returned path is canonical as far as the existing ancestor allows.
   */
  resolveForWrite(
    input: string,
    options: {
      extension?: string;
      extensions?: readonly string[];
      appendExtensionIfMissing?: boolean;
      allowAllowedRoot?: boolean;
    } = {},
  ): ResolvedWritePath {
    const abs = this.absolute(input);
    const extensions = options.extensions ?? (options.extension ? [options.extension] : undefined);
    const withExt = this.checkExtension(abs, extensions, options.appendExtensionIfMissing ?? false, input);

    let exists = false;
    let existingKind: PathKind | undefined;
    let canonical: string;

    let lst: fs.Stats | null = null;
    try {
      lst = fs.lstatSync(withExt);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") {
        throw new ToolError("INVALID_PATH", `Cannot inspect path "${input}": ${(error as Error).message}`);
      }
    }
    if (lst) {
      exists = true;
      try {
        canonical = fs.realpathSync(withExt);
      } catch (error) {
        throw new ToolError(
          "INVALID_PATH",
          `Path "${input}" is a broken symlink or cannot be resolved: ${(error as Error).message}`,
        );
      }
      const info = statKind(canonical);
      existingKind = info?.kind;
    } else {
      canonical = canonicalizeMissing(withExt);
    }

    this.assertInside(canonical, input);
    const isAllowedRoot = this.roots.includes(canonical);
    if (isAllowedRoot && !options.allowAllowedRoot) {
      throw new ToolError(
        "INVALID_PATH",
        `Refusing to use an allowed root directory itself as a file target: "${canonical}".`,
      );
    }
    return {
      path: canonical,
      exists,
      ...(existingKind === undefined ? {} : { existingKind }),
      isAllowedRoot,
    };
  }

  /** Ensure the parent directories exist (only call after path checks passed). */
  ensureParentDirectory(canonicalTarget: string): void {
    const parent = path.dirname(canonicalTarget);
    this.assertInside(parent, parent);
    fs.mkdirSync(parent, { recursive: true });
    const realParent = fs.realpathSync(parent);
    this.assertInside(realParent, parent);
    if (realParent !== parent) {
      throw new ToolError("INVALID_PATH", `Parent directory resolved unexpectedly to "${realParent}".`);
    }
  }
}
