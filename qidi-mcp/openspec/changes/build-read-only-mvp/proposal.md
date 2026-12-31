## Why

Users need to inspect a Q2 Combo and local slicer profiles independently.
A shared read-only interface lets a terminal and an MCP client report the
same observations without granting either client control over the printer.

## What Changes

- Build the Rust executable described by the existing CLI specification.
- Add status discovery and offline preset indexing behind shared services.
- Expose two MCP tools over stdio and verify parity with the CLI.
- Track physical compatibility separately from simulated results.

## Capabilities

### New Capabilities

- `read-only-services`: Status, local profiles and bounded MCP access.

### Modified Capabilities

None. The existing CLI contract remains unchanged.

## Impact

Adds Rust dependencies, platform CI and synthetic test fixtures. No printer
writes, profile edits, slicing, image downloads or package publication.
