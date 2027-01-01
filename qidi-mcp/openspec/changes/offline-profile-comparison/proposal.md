## Why

Users who keep QIDI Studio and OrcaSlicer presets on the same machine need to
compare the effective values of two local presets without opening either
slicer. Profile listing only names presets and does not show inherited values
or differences. The research notes require offline profile access, explicit
roots, resolved inheritance and distinct Q2 and Q2C identities.

## What Changes

- Add an offline comparison operation that compares two explicitly selected
  resolved presets, including presets from different slicers.
- Compare effective values after same-kind inheritance resolution, including
  shared filament bases, and report typed per-key differences with stable order.
- Reject hidden bases, broken inheritance chains and ambiguous selectors with
  diagnostics that omit absolute paths and raw profile contents.
- Expose the operation as `qidic profiles compare` in text and JSON and as the
  `profiles_compare` MCP tool with the same decoded result data.
- Reuse the existing local profile roots, configuration and adapters. Require
  explicit selectors and never pair presets by display name, bundle name or
  model guess.

Out of scope: automatic preset pairing, cross-slicer key alias mapping,
profile editing or migration, slicing, printer or network access, firmware
claims, and verification with real profiles or hardware.

## Capabilities

### New Capabilities

- `profile-comparison`: Read-only offline comparison of resolved local presets.

### Modified Capabilities

None. Existing listing and printer requirements remain unchanged. When
implemented, tool discovery adds `profiles_compare` alongside the existing
read-only tools.

## Impact

Adds comparison models, a comparison service, shared in-process entry points,
one CLI subcommand and one MCP tool. Adds synthetic fixtures and documentation.
No profile files, configuration files, printer state, workflows or real user
data are modified.
