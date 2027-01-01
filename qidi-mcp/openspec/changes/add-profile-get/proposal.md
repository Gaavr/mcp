## Why

Users and MCP clients can list local presets and compare two effective
presets, but cannot inspect the effective values of one selected preset
without opening a slicer or reading raw profile files. Raw effective values
contain arbitrary metadata, strings, absolute paths, credentials and custom
G-code, so printing the whole resolved object would leak sensitive data.

## What Changes

- Add an offline read-only inspection operation for one explicitly selected
  local preset in QIDI Studio or OrcaSlicer, reusing the existing
  `ProfileSelector` and `resolve_effective_preset` inheritance resolution.
- Expose the operation as `qidic profiles get` in text and JSON and as the
  `profile_get` MCP tool with identical decoded result data.
- Filter effective values through a per-kind allowlist of safe printing
  parameters with typed value validation (finite numbers, declared booleans
  and bounded numeric arrays only); omit unlisted keys and wrong-typed values
  without echoing their names or contents.
- Reuse the effective comparison privacy filtering and diagnostics: presets
  are identified by display metadata and relative identity only, and errors
  never include absolute paths, raw file contents, configuration contents or
  secrets.
- Reject unknown, ambiguous, hidden-base and broken-inheritance selections
  with structured diagnostics and no partial parameter output.
- Never construct a printer client, connect to a printer, launch a process,
  access the network or modify profiles or configuration.

Out of scope: editing presets, showing arbitrary raw or unlisted settings,
custom G-code, file paths, firmware claims, slicer invocation, printer
access, and verification with real profiles or hardware.

## Capabilities

### New Capabilities

- `profile-inspection`: Read-only offline inspection of one effective local
  preset through a kind-scoped typed parameter allowlist.

### Modified Capabilities

None. Existing profile listing and comparison requirements remain unchanged.
When implemented, tool discovery adds `profile_get` alongside the existing
read-only tools.

## Impact

Adds profile inspection models, an allowlist filter, an offline inspection
service, one CLI subcommand, one in-process entry point, one MCP tool,
synthetic fixtures, tests and documentation. No profile files, configuration
files, printer state, workflows or real user data are modified.
