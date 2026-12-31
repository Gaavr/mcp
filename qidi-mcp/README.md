# qidi-mcp

An independent project for QIDI printers, unaffiliated with QIDI Tech.

**Planning stage.** The planned Rust executable `qidic` will provide a CLI
and an MCP server over stdio on macOS and Linux. No executable is available yet.

The first milestone targets read-only status queries on a Q2 Combo and local
profile inspection for QIDI Studio and OrcaSlicer. Printer access and profile
inspection should work independently. QIDI Box support requires verification.

## Development

With Node.js 24 and npm, run `npm ci`, then `npx openspec validate --all --strict`.
See [the CLI specification](openspec/specs/cli/spec.md).

Use English for documentation, specifications, issues, code comments and commit messages.

See the [implementation research](docs/research.md) for proposed milestones and open questions,
and [profile roots](docs/profile-roots.md) for verified slicer locations and explicit root configuration.
