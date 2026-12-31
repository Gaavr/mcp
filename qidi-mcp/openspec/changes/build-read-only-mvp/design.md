## Context

The [research notes](../../../docs/research.md) identify firmware and
preset differences that require independent verification.

## Goals / Non-Goals

Support macOS and Linux without requiring hardware in CI. Defer printer
control, cloud accounts, automatic network discovery and slicer execution.

## Decisions

Use one Cargo package with a thin qidic binary. Both transports call typed
status and profile services. Construct adapters lazily so an invalid printer
configuration cannot prevent offline inspection. Keep configuration local.
MCP callers cannot supply arbitrary URLs, paths or commands.

The Moonraker adapter uses a configured base URL, a finite request deadline,
no redirects and an allowlist of GET routes. Query only discovered objects.
Return readiness separately from measurements. Preserve nulls through JSON.

Each slicer adapter indexes its own bundled and user roots. Key presets by
slicer, kind, origin and relative identity. Resolve parents within the same
slicer using a visiting set and cache. Report ambiguous references explicitly.
Expose display fields and diagnostics without raw config or absolute paths.

## Risks / Trade-offs

- Firmware variations may hide objects. Report unavailable values and record
  compatibility by firmware version.
- Broken presets can affect descendants. Isolate errors to affected entries.
- Synthetic data cannot establish hardware support. Keep the hardware matrix
  marked unverified until the opt-in checks pass.

## Migration Plan

No existing runtime state requires migration. Removing the binary leaves
printer and slicer state unchanged.

## Open Questions

Which firmware objects expose Box state? Which roots and parent precedence
apply to each supported slicer version? Record evidence before assuming defaults.
