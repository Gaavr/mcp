## Why

Users need one read-only way to check whether the local `qidic` configuration
is usable without contacting a printer or touching real slicer profiles.
`qidic status` and `qidic profiles list` fail on configuration errors without
reporting both independent sections together, and their normal output is not a
configuration diagnostic report. Privacy also requires that troubleshooting
output never reveals raw paths, configuration values or secrets.

## What Changes

- Add the `qidic doctor` CLI command for read-only offline configuration
  diagnostics in text and JSON.
- Reuse the existing configuration path resolution (`--config`, `QIDIC_CONFIG`,
  `./qidic.toml`) and `ConfigFile::load()` so the `[printer]` and `[profiles]`
  sections are validated independently with existing error kinds and messages.
- Report explicit `ok` or `error` status per section and overall, with fixed
  text and JSON field contracts and defined exit codes, including missing or
  malformed configuration files and section validation failures.
- Omit the configuration path, absolute profile root paths, configuration
  values, file contents and secrets from output, stderr and diagnostics.
- Verify offline behavior: no network probes, no printer client construction,
  no profile root or profile file reads, no subprocess launches, no
  configuration or profile writes and no MCP tool changes.
- Document the command, output contract, exit behavior, privacy guarantees and
  non-goals using synthetic examples.

Out of scope: printer connectivity or status probes, profile root existence
checks, profile indexing or comparison through doctor, configuration file
creation or repair, secrets inspection, MCP tools and hardware or real-profile
verification.

## Capabilities

### New Capabilities

- `offline-doctor`: Read-only offline configuration diagnostics for the
  `qidic doctor` CLI command.

### Modified Capabilities

None. Existing CLI, profile listing, comparison and MCP requirements remain
unchanged; no MCP tool is added or modified.

## Impact

Adds doctor report models, a configuration-only diagnostic service, one CLI
subcommand with an in-process entry point, synthetic tests and documentation.
No printer access, network access, MCP tool surface, configuration files,
profile roots or profile files are changed.
