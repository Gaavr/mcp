# Offline configuration doctor

`qidic doctor` checks whether the resolved local configuration file is readable
and whether both configuration sections are valid, without contacting a printer
or touching real slicer profiles. It is read-only and offline: it reads only
the configuration file and never probes the network, constructs a printer
client, reads profile roots or profile files, starts subprocesses, writes files
or changes the MCP tool surface. Every example in this document uses synthetic
names, paths and values.

See [local configuration](configuration.md) for configuration fields and
validation rules and [profile comparison](profile-comparison.md) for the
separate read-only profile command.

## Usage

```sh
qidic doctor --config config.toml
qidic doctor --format text --config config.toml
qidic doctor --json --config config.toml
qidic doctor --format json --config config.toml
```

| Flag | Values | Default | Meaning |
| --- | --- | --- | --- |
| `--config PATH` | relative or absolute path | resolved configuration path | Explicit local TOML configuration file |
| `--format` | `text` or `json` | `text` | Report format |
| `--json` | flag | off | Shortcut for `--format json` |

The default output and `--format text` are identical. `--json` and
`--format json` are identical. A completed diagnostic report is always written
to stdout, including missing-file, malformed-TOML and section-validation
results, and stderr stays empty for every completed report.

## Path resolution

`qidic doctor` resolves the configuration path with the same order as the other
commands:

1. `--config PATH` on the command line.
2. The `QIDIC_CONFIG` environment variable, when set to a non-empty value.
3. `qidic.toml` in the current working directory.

The resolved path is never printed in output, diagnostics, stderr or errors.
`--config` and `QIDIC_CONFIG` accept relative and absolute paths.

## Independent section validation

The doctor reads the configuration file once through the existing
`ConfigFile::load()` path and validates the `[printer]` and `[profiles]`
sections independently. It does not add parsing or validation rules and reports
only existing error kinds and privacy-safe messages.

| Configuration state | `printer` | `profiles` | Overall |
| --- | --- | --- | --- |
| Readable valid TOML, both sections valid | `ok` | `ok` | `ok` |
| Invalid `[printer]`, valid `[profiles]` | error `invalid_printer_config` | `ok` | error |
| Valid `[printer]`, invalid `[profiles]` | `ok` | error `invalid_profile_config` | error |
| `[printer]` section absent | error `invalid_printer_config` (`missing [printer] section`) | `ok` when profiles are valid | error |
| `[profiles]` section absent | `ok` | `ok` (optional, defaults apply) | `ok` |
| File missing or unreadable | error `config_read` | error `config_read` | error |
| File is not valid TOML | error `config_read` | error `config_read` | error |

Missing or unreadable files report the kind `config_read` with the message
`could not read configuration file`. Invalid TOML reports `config_read` with
`configuration file is not valid TOML`. `[profiles]` validation covers only
configuration syntax and absolute-path rules from `ConfigFile`: configured
profile root paths do not need to exist, and doctor never checks, scans or
reads them.

## Synthetic example

The following synthetic configuration has a valid printer section and two
synthetic absolute profile root paths that do not need to exist:

```toml
[printer]
base_url = "http://192.0.2.10:7125"
api_key = "synthetic-example-key"

[profiles]
qidi_studio_roots = ["/synthetic/qidi-studio"]
orca_slicer_roots = ["/synthetic/orca-slicer"]
```

Running `qidic doctor --config config.toml` (or with `--format text`) prints
this text block and exits `0`:

```text
Status: ok
Printer: ok
Profiles: ok
```

Running `qidic doctor --json --config config.toml` (or with `--format json`)
prints this pretty-printed JSON object with a trailing newline and exits `0`:

```json
{
  "status": "ok",
  "sections": {
    "printer": {
      "status": "ok",
      "error_kind": null,
      "message": null
    },
    "profiles": {
      "status": "ok",
      "error_kind": null,
      "message": null
    }
  }
}
```

## Fixed text and JSON contract

Text output is one stdout block with three lines in this order:

```text
Status: <ok|error>
Printer: <section>
Profiles: <section>
```

A section is `ok` or `error [<error_kind>]: <message>`. For example, a
synthetic configuration with an invalid printer URL and valid profiles reports:

```text
Status: error
Printer: error [invalid_printer_config]: printer.base_url must use http or https
Profiles: ok
```

The JSON field contract is fixed and contains no other fields at any level:

- Top level: `status`, `sections`.
- `sections`: `printer`, `profiles`.
- Each section: `status`, `error_kind`, `message`.

`status` is `ok` or `error`. `error_kind` and `message` are always present:
they are `null` when the section status is `ok`, and strings carrying the
existing error kind and privacy-safe message when the section status is
`error`. Overall `status` is `ok` only when both sections are `ok`. JSON output
is pretty-printed with stable field order and ends with a newline. No path,
configuration value, raw file content or extra field is permitted.

## Exit semantics

- Exit `0` only when the configuration file is readable, valid TOML and both
  sections report `ok`.
- Exit `1` when the configuration file is missing or unreadable, is not valid
  TOML, or either section reports `error`. The complete text or JSON diagnostic
  report is still written to stdout and stderr stays empty.
- An internal output write or JSON serialization failure exits `1`, writes
  `Error [internal]: <message>` to stderr and writes no report to stdout.

Diagnostic failures are the doctor's result, not an error envelope: no
`Error [<kind>]: <message>` line is written to stderr for missing or invalid
configuration.

## Privacy guarantees

Output, JSON fields, diagnostics, stderr and errors never contain the
configuration file path, absolute profile root paths, configuration values
including `base_url` and `api_key`, raw configuration or profile file contents
or secrets. Only explicit statuses and existing static error kinds and
privacy-safe messages are emitted.

For example, a missing configuration file reports `config_read` with
`could not read configuration file` without the path, and a malformed file
reports `config_read` with `configuration file is not valid TOML` without the
raw TOML. Invalid profile root paths never echo the configured path. Relevant
error kinds are `config_read`, `invalid_printer_config`,
`invalid_profile_config` and `internal`.

## Non-goals

`qidic doctor` explicitly does not:

- probe the network, contact the configured printer or check printer status;
- construct or use printer clients, Moonraker clients or status observers;
- read profile roots or profile files, check root existence, scan presets or
  resolve profile inheritance;
- start or invoke a slicer, printer tool or any other subprocess;
- write or repair configuration, profile, temporary or system files;
- add, change or expose an MCP tool, including any doctor tool over `qidic
  serve`.

A configuration with valid syntax can still reference missing profile roots or
an unreachable printer and still report `ok`; use `qidic status` and
`qidic profiles list` for those observations. `qidic doctor` also never
validates whether an `api_key` value is correct because it performs no
connection or secret inspection.
