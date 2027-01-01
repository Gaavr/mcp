## Context

`qidic` already resolves its local TOML configuration from `--config PATH`,
then a non-empty `QIDIC_CONFIG`, then `./qidic.toml` in the current working
directory. `ConfigFile::load()` reads the file once and returns independent
results for the `[printer]` and `[profiles]` sections. Existing errors use
static, privacy-safe messages and stable error kinds such as `config_read`,
`invalid_printer_config` and `invalid_profile_config`.

`qidic status` connects to the configured printer, while `qidic profiles list`
and `qidic profiles compare` read profile roots. Neither command is a combined
configuration report, and neither is suitable for checking both sections
offline. This change adds only a planning artifact: no implementation, MCP
tool, network probe, real profile inspection or hardware verification.

## Goals / Non-Goals

- Provide one read-only offline command that reports whether the resolved
  configuration file is readable and whether both configuration sections are
  valid, with explicit per-section statuses.
- Reuse existing configuration path resolution, validation and error messages.
- Expose deterministic text and JSON output with fixed fields and clear exit
  semantics, including missing or malformed configuration files.
- Guarantee privacy: output, errors and stderr never contain the configuration
  path, absolute profile root paths, configuration values, file contents or
  secrets.
- Verify no network probes, printer clients, profile reads, subprocesses,
  writes or MCP tool changes.
- Out of scope: printer reachability or status, profile root existence checks,
  profile file scanning or inheritance resolution, writing or repairing
  configuration, listing configuration values, secrets inspection, MCP doctor
  tool, real profiles or hardware.

## Decisions

### Configuration resolution and independent sections

The doctor CLI resolves the configuration path with the same order as the
other commands: `--config PATH`, then non-empty `QIDIC_CONFIG`, then
`./qidic.toml` in the current working directory. The path resolution stays in
the CLI layer; tests use synthetic temporary configuration paths and synthetic
`HOME`/`XDG_CONFIG_HOME` for child processes.

The doctor service reuses `ConfigFile::load()`. It does not parse TOML, add
validation rules or read sections through separate file reads. `load()` reads
the file once and returns independent printer and profile results, so:

- a readable valid file with an invalid `[printer]` section reports printer
  `error` with `invalid_printer_config` and profiles `ok` when valid;
- a readable valid file with an invalid `[profiles]` section reports profiles
  `error` with `invalid_profile_config` and printer `ok` when valid;
- an absent `[profiles]` section reports profiles `ok` because the existing
  configuration semantics treat it as optional and use defaults;
- an absent `[printer]` section reports printer `error` with
  `invalid_printer_config` and the existing message `missing [printer]
  section`;
- a missing or unreadable file reports both sections `error` with
  `config_read` and the existing message `could not read configuration file`;
- a file that is not valid TOML reports both sections `error` with
  `config_read` and the existing message `configuration file is not valid
  TOML`.

Only existing `Error::kind()` and `Error::message()` values are reported. No
configuration values, paths, TOML contents or raw parser diagnostics are
included. Tests use synthetic configuration files only and never the
operator's real configuration, profile roots or printer.

### Report model and fixed JSON contract

Add typed report models in a new doctor module and export them from the
library so tests can decode JSON output and assert the contract:

- report status: `ok` when both sections are `ok`, otherwise `error`;
- section status: `ok` or `error`;
- errors carry the existing error kind as a static string and the existing
  privacy-safe message.

The JSON contract is fixed and contains no other fields at any level:

- top level: `status`, `sections`;
- `sections`: `printer`, `profiles`;
- each section: `status`, `error_kind`, `message`.

`error_kind` and `message` are always present: they are `null` when the section
status is `ok` and strings when it is `error`. JSON output is pretty-printed
with stable field order and ends with a newline.

Text output is one stdout block with three lines in this order:

```text
Status: ok
Printer: ok
Profiles: ok
```

or, for a failed section:

```text
Status: error
Printer: error [invalid_printer_config]: printer.base_url must use http or https
Profiles: ok
```

Every section line is `Printer: ok`, `Profiles: ok`, `Printer: error
[<error_kind>]: <message>` or `Profiles: error [<error_kind>]: <message>`.
Section order is always printer then profiles. The JSON field contract is fixed
before the CLI task implements rendering, and the documentation task asserts
its synthetic example against actual CLI output.

### CLI entry point, output and exit semantics

Add `qidic doctor` with `--config PATH`, `--format text|json` (default `text`)
and `--json` as shorthand for `--format json`. Add an in-process entry point
`doctor_entry(input, stdout, stderr) -> ExitCode` taking a typed input
containing the resolved configuration path and output format plus separate
output writers. The production wrapper resolves configuration arguments and
passes process standard streams. Tests invoke the same in-process entry point
with buffers and also run the CLI binary for resolution and process-boundary
checks.

A completed diagnostic report is always written to stdout in the requested
format, including missing-file, malformed-TOML and section-validation failures.
Diagnostic failures are the doctor's result, not an error envelope:

- exit `0` when the configuration file is readable, valid TOML and both
  sections report `ok`;
- exit `1` when the configuration file is missing or unreadable, is not valid
  TOML, or either section reports `error`;
- exit `1` with `Error [internal]: <message>` on stderr and no report when an
  internal write or JSON serialization failure occurs, matching existing
  command error handling.

No partial JSON or mixed stderr diagnostic is produced for normal diagnostic
results; stderr stays empty for every completed report. No comparison or status
MCP tools, MCP discovery output or `qidic serve` behavior change.

### Offline and privacy boundaries

The doctor service takes only a configuration path and uses only
`ConfigFile::load()`. It has no printer client factory, printer status
observer, Moonraker client, HTTP client, process launcher, profile resolver or
profile reader. It does not construct `Composition` or `Services` and does not
call `RootEnvironment`. It does not check whether configured profile roots
exist, so `[profiles]` validation is limited to existing configuration syntax
and absolute-path validation from `ConfigFile`. It never writes configuration,
profile, temporary or system files.

Privacy is enforced by construction: the report model has no path, value or
raw-content fields; only existing static error messages and kinds are copied.
Tests inject sentinel values into a synthetic configuration (configuration
path, `api_key`, absolute synthetic root paths, `base_url` pointing at a local
recording listener) and assert no sentinel appears in stdout, stderr, JSON or
errors, zero accepted connections, unchanged file snapshots and no sentinel
PATH shim marker files for CLI subprocesses. Static source checks assert the
doctor implementation contains no network, printer client, process-launch or
file-write call. Existing profile/comparison behavior and fixtures remain
untouched, and MCP exact tool discovery tests continue to pass unchanged.

## Risks / Trade-offs

- Doctor reports configuration validity only: valid configuration can still
  reference missing profile roots or an unreachable printer. This is deliberate
  so doctor stays offline and never reads real profiles or probes the printer;
  `qidic status` and `qidic profiles list` cover those observations.
- Reusing existing error messages keeps privacy and consistency but does not
  offer field-level repair hints beyond current validation messages. Changing
  configuration messages remains out of scope.
- Doctor cannot detect whether an `api_key` value is wrong because no
  connection or secret inspection occurs. That remains a status concern.

## Migration Plan

No persistent state, configuration format, profile format or MCP tool surface
changes. Existing commands and files are untouched. Removing the command leaves
configuration, profiles and MCP clients unchanged.

## Open Questions

Should a later change add optional root-existence summaries or an MCP doctor
tool? Both are intentionally excluded here because they would need explicit
privacy rules for paths or expand the MCP tool surface; current scope stays
configuration-only and CLI-only.
