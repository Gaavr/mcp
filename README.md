# mcp

Локальные MCP-серверы в одном репозитории.

- [qidi-mcp](qidi-mcp/README.md) — `qidic`: CLI и MCP-сервер на Rust для статуса 3D-принтеров QIDI и локальных профилей QIDI Studio / OrcaSlicer.
- [numbers-mcp](numbers-mcp/README.md) — MCP-сервер на TypeScript/Node.js для управления Apple Numbers на macOS через AppleScript.

## Сборка и тесты

```sh
# qidi-mcp
cd qidi-mcp && cargo test --locked

# numbers-mcp
cd numbers-mcp && npm test
```

## CI

Workflows лежат в `.github/workflows/` в корне. Gitleaks проверяет весь репозиторий (monorepo). Workflows QIDI (`qidi-rust.yml`, `qidi-spec.yml`) запускаются с `working-directory: qidi-mcp`.
