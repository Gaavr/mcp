# qidi-mcp

An independent project for QIDI printers, unaffiliated with QIDI Tech.

`qidic` is a read-only Rust executable for macOS and Linux. It provides a CLI
and an MCP server over stdio. Printer status queries target Moonraker on a Q2
Combo, and local profile inspection reads QIDI Studio and OrcaSlicer presets.
Printer access and profile inspection work independently. [QIDI Box telemetry](docs/box.md)
is available through `qidic box --json` and the `box_status` MCP tool.

## Build locally

Install Rust 1.89 or newer (edition 2024; the locked dependency versions
require 1.89) and run from a clean checkout:

```sh
cargo build --locked
cargo test --locked
cargo run --locked -- --help
```

The executable is written to `target/debug/qidic` for development. Use
`cargo build --locked --release` for `target/release/qidic`. Formatting and lint
checks match CI:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
```

The OpenSpec check requires Node.js 24 and npm:

```sh
npm ci
npx openspec validate --all --strict
```

## Configuration

`qidic` reads a local TOML file. `--config PATH` selects it; otherwise
`QIDIC_CONFIG` is used, then `./qidic.toml` in the current directory.
Configuration is local and is never sent to MCP clients. Keep a file that may
hold an API key outside the checkout. `qidic.toml` is ignored by git at any
path in the repository except the synthetic `qidi-mcp/examples/qidic.toml`,
and `/config.toml` is ignored at the repository root. See
[configuration](docs/configuration.md) for every field, validation rule and
error type, and [the example](examples/qidic.toml).

```toml
[printer]
base_url = "http://192.0.2.10:7125"
timeout_ms = 5000

[profiles]
orca_slicer_roots = ["/absolute/path/to/slicer/profiles"]
```

## Usage

```sh
# Printer status as text or JSON; no slicer needs to be installed.
qidic status --config config.toml
qidic status --json --config config.toml

# Offline local profile listing; no network call is made.
qidic profiles list --config config.toml
qidic profiles list --json --config config.toml

# Offline comparison of two explicitly selected local presets.
qidic profiles compare --config config.toml \
  --left-slicer qidi_studio --left-kind process --left-origin user \
  --left-id process/synthetic-left \
  --right-slicer orca_slicer --right-kind process --right-origin user \
  --right-id process/synthetic-right

# Offline configuration diagnostics; no printer, network, profile reads or writes.
qidic doctor --config config.toml
qidic doctor --json --config config.toml

# MCP server over stdio (stdout carries protocol messages only).
qidic serve --config config.toml
```

Both output flags accept `--format text|json`; `--json` is a shortcut for
`--format json`. Errors are written to stderr and exit with a nonzero status.
`profiles list` writes diagnostics to stderr in text mode and includes them in
the JSON listing's `diagnostics` array. `profiles compare` renders text
diagnostics in the same stdout text block after the differences and includes
them in the comparison JSON object's `diagnostics` field.

## Offline profile comparison

`qidic profiles compare` and the MCP tool `profiles_compare` compare two
explicitly selected local presets offline without a printer, network access,
slicer executable or file writes, selecting each side with `--left-*` and
`--right-*` flags such as `--left-slicer` and `--left-origin` or with `left` and
`right` selector objects over MCP. See
[profile comparison](docs/profile-comparison.md) for selector syntax,
effective-value semantics, output fields, privacy guarantees and exit behavior;
a completed comparison, including one with differences, exits 0 and failures
exit 1.

## Offline configuration doctor

`qidic doctor` checks whether the resolved local configuration file is readable
and whether the `[printer]` and `[profiles]` sections are valid independently.
It accepts `--config PATH`, `--format text|json` and `--json`. It always prints
a complete diagnostic report to stdout with empty stderr and exits 0 only when
the file is readable, valid TOML and both sections are `ok`; missing, malformed
or invalid configuration still produces a report and exits 1. Output omits the
configuration path, profile root paths, configuration values and secrets. It
never probes the network, constructs printer clients, reads profiles, runs
subprocesses, writes files or adds an MCP tool. See
[offline configuration doctor](docs/doctor.md) for path resolution, the fixed
text and JSON contract, exit semantics, privacy guarantees and non-goals.

## Smoke test from a clean checkout

With Rust installed and no printer or slicer, run:

```sh
cargo run --locked -- profiles list --config examples/qidic.toml
cargo run --locked -- --version
```

The profile listing exits successfully with empty output because the example
roots do not exist on a clean machine. For a full status smoke test, run the
test suite, which uses a recording mock Moonraker server:

```sh
cargo test --locked
```

## Codex and OpenCode

Ready-to-copy configuration snippets are in [examples](examples) and explained
in [MCP client setup](docs/clients.md). Build the binary first, then point the
client at its absolute path and an absolute configuration file path.

## Documentation

- [CLI specification](openspec/specs/cli/spec.md)
- [Local configuration](docs/configuration.md)
- [Offline configuration doctor](docs/doctor.md)
- [Offline profile comparison](docs/profile-comparison.md)
- [MCP client setup for Codex and OpenCode](docs/clients.md)
- [Profile roots](docs/profile-roots.md)
- [Implementation research](docs/research.md)

Use English for documentation, specifications, issues, code comments and commit messages.
