## ADDED Requirements

### Requirement: Offline configuration diagnostics only
`qidic doctor` SHALL read only the resolved local configuration file and SHALL
NOT connect to or probe a printer or network, start or invoke a slicer or any
other subprocess, read profile roots or profile files, write or modify any
configuration, profile or system file, or add or change any MCP tool.

#### Scenario: No network or printer access
- **WHEN** the configuration contains a valid printer URL pointing at a local
  recording listener and the user runs `qidic doctor`
- **THEN** the command completes from the local configuration file and the
  listener accepts no connection

#### Scenario: No profile reads or writes
- **WHEN** the configuration sets explicit synthetic profile root paths and
  the user runs `qidic doctor`
- **THEN** the command reports section status without reading profile roots or
  profile files, and the configuration file and profile directories remain
  byte-for-byte unchanged

#### Scenario: No subprocess launch
- **WHEN** sentinel slicer and printer executables are reachable on `PATH`
- **THEN** no subprocess is launched and no marker file is created

#### Scenario: MCP tool surface unchanged
- **WHEN** the MCP server tool discovery runs after this change
- **THEN** the discovered tools are unchanged and no doctor tool is exposed

### Requirement: Reused configuration resolution and independent sections
`qidic doctor` SHALL resolve its configuration path using the existing order:
`--config PATH`, then non-empty `QIDIC_CONFIG`, then `./qidic.toml` in the
current working directory. It SHALL reuse `ConfigFile::load()` so the
`[printer]` and `[profiles]` sections are validated independently with existing
error kinds and privacy-safe messages, and SHALL report a missing or unreadable
file and invalid TOML for both sections as `config_read`.

#### Scenario: Invalid printer section
- **WHEN** a synthetic configuration has an invalid `[printer]` section and a
  valid `[profiles]` section
- **THEN** the report reports printer `error` with `invalid_printer_config` and
  profiles `ok`

#### Scenario: Invalid profiles section
- **WHEN** a synthetic configuration has a valid `[printer]` section and an
  invalid `[profiles]` section
- **THEN** the report reports profiles `error` with `invalid_profile_config`
  and printer `ok`

#### Scenario: Missing configuration file
- **WHEN** the resolved configuration file does not exist or cannot be read
- **THEN** both sections report `error` with kind `config_read` and the
  message `could not read configuration file`, and the overall status is
  `error`

#### Scenario: Malformed configuration file
- **WHEN** the resolved configuration file is not valid TOML
- **THEN** both sections report `error` with kind `config_read` and the
  message `configuration file is not valid TOML`, and the overall status is
  `error`

#### Scenario: Absent optional profiles section
- **WHEN** a readable valid configuration file omits `[profiles]` but has a
  valid `[printer]` section
- **THEN** printer and profiles both report `ok` and the overall status is `ok`

#### Scenario: Validation only
- **WHEN** a synthetic configuration contains valid syntax and absolute
  profile root paths that do not exist
- **THEN** doctor reports the sections `ok` without checking whether the
  roots exist

### Requirement: Explicit text and JSON status
`qidic doctor` SHALL report an explicit `ok` or `error` status overall and for
each section in text and JSON output. Text output SHALL be one stdout block
with `Status:` followed by `Printer:` then `Profiles:` lines. JSON output SHALL
be pretty-printed with stable field order and end with a newline.

#### Scenario: Successful text report
- **WHEN** the resolved configuration is valid and both sections report `ok`
- **THEN** the text report prints `Status: ok`, `Printer: ok` and
  `Profiles: ok` on three lines in that order

#### Scenario: Failed text report
- **WHEN** a section reports `error`
- **THEN** the text report prints `Status: error` and the affected section line
  as `Printer: error [<error_kind>]: <message>` or `Profiles: error
  [<error_kind>]: <message>`

#### Scenario: Successful JSON report
- **WHEN** the resolved configuration is valid and both sections report `ok`
- **THEN** the JSON report shows overall and section statuses `ok` with the
  fixed fields and exits with code 0

### Requirement: Fixed JSON report fields
JSON output SHALL contain only `status`, `sections`, `sections.printer`,
`sections.profiles` and, on each section, `status`, `error_kind` and `message`.
`error_kind` and `message` SHALL be `null` for an `ok` section and strings for
an `error` section. No other fields are permitted at any level.

#### Scenario: Only documented fields
- **WHEN** `qidic doctor` prints a completed report as JSON
- **THEN** every top-level key, nested section key and per-section key matches
  the fixed field contract exactly and no sentinel values appear

#### Scenario: Error section fields
- **WHEN** a section reports `error`
- **THEN** its JSON object has `status` `error`, `error_kind` equal to the
  existing error kind and `message` equal to the existing privacy-safe message

### Requirement: Exit semantics
`qidic doctor` SHALL print a complete report to stdout for every diagnostic
result, including missing or invalid configuration, and SHALL write nothing to
stderr for diagnostic results. It SHALL exit 0 only when the file is readable,
valid TOML and both sections are `ok`, and exit 1 when any section is `error`
or the file cannot be read or parsed.

#### Scenario: Successful exit
- **WHEN** the resolved configuration is readable, valid TOML and both
  sections are `ok`
- **THEN** the command exits with code 0 and empty stderr

#### Scenario: Diagnostic failure is not an error envelope
- **WHEN** the resolved configuration is missing, malformed or has an invalid
  section
- **THEN** the command prints the complete text or JSON report to stdout,
  writes nothing to stderr, and exits with code 1

#### Scenario: Internal failure
- **WHEN** report output cannot be written or serialized
- **THEN** the command writes `Error [internal]: <message>` to stderr and exits
  with code 1 without a partial report

### Requirement: Format flags and in-process entry point
`qidic doctor` SHALL support `--format text|json` with default `text` and
`--json` as shorthand for `--format json`. The CLI SHALL expose an in-process
entry point that accepts typed input and output writers, returning the process
exit code without reading process arguments or standard streams.

#### Scenario: Format flags
- **WHEN** the command runs with no format flag, `--format text`, `--format
  json` or `--json`
- **THEN** the default and `--format text` outputs are identical, and the
  `--format json` and `--json` outputs are identical

#### Scenario: In-process entry point
- **WHEN** tests invoke the doctor CLI entry point in process with synthetic
  input
- **THEN** it writes to the supplied output writers and returns the exit code
  without reading process arguments or standard streams

### Requirement: Private diagnostics and output
`qidic doctor` output, JSON fields, diagnostics, stderr and errors SHALL omit
the configuration file path, absolute profile root paths, configuration
values including `base_url` and `api_key`, raw configuration or profile file
contents and secrets. Only existing static error kinds and messages and
explicit statuses SHALL be emitted.

#### Scenario: Missing file omits path
- **WHEN** the resolved configuration file is missing
- **THEN** stdout and stderr omit the configuration path while reporting the
  `config_read` status

#### Scenario: Sentinel values never leak
- **WHEN** a synthetic configuration contains sentinel values in its path,
  `api_key`, `base_url`, root paths and raw TOML content, including in a
  failing section
- **THEN** no sentinel value or raw path appears in text output, JSON output,
  diagnostics or stderr

#### Scenario: Malformed TOML omits raw contents
- **WHEN** a synthetic configuration file is malformed TOML containing
  sentinel text
- **THEN** the report emits only the fixed `configuration file is not valid
  TOML` message without raw TOML content or the path
