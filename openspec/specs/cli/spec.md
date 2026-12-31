# CLI Specification

## Purpose

Provide one executable for terminal users and MCP clients on macOS and Linux.

## Requirements

### Requirement: Independent printer access
`qidic status` SHALL read the configured printer's status without launching a slicer.

#### Scenario: No slicer installed
- **WHEN** the printer is reachable and the user runs `qidic status` without a slicer installed
- **THEN** the command prints the printer status and exits with code 0

### Requirement: MCP transport
`qidic serve` SHALL use stdio and reserve stdout exclusively for MCP messages.

#### Scenario: Startup diagnostics
- **WHEN** the server emits a diagnostic during startup
- **THEN** the diagnostic appears on stderr only

### Requirement: Local profiles
`qidic profiles list` SHALL read QIDI Studio and OrcaSlicer profiles without connecting to a printer.

#### Scenario: Printer offline
- **WHEN** both slicers have local profiles and the printer is offline
- **THEN** the command lists the profiles and their source slicers without modifying any files
