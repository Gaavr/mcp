## 1. Rust foundation

- [x] 1.1 Create the qidi-mcp Cargo package and qidic binary with publishing disabled. Commit Cargo.lock and test help and version output.
- [x] 1.2 Define typed status, preset summary and error models. Test JSON round trips for zero, missing and unavailable values.
- [x] 1.3 Load printer and profile configuration independently. Test that invalid settings for one service leave the other usable.
- [x] 1.4 Run formatting, Clippy and locked tests on macOS and Linux alongside OpenSpec validation.

## 2. Printer status (after 1.2 and 1.3)

- [x] 2.1 Build a recording mock server for ready, starting and disconnected Klipper states. Verify startup skips telemetry queries.
- [x] 2.2 Implement server info and object discovery with deadlines. Test authentication failure, malformed JSON, redirects and timeouts.
- [x] 2.3 Query supported print, progress and temperature fields. Test missing sensors and zero progress separately.
- [x] 2.4 Assert every recorded request uses GET and an allowed route. Fail tests on writes, uploads or redirects to another host.
- [x] 2.5 Wire qidic status to text and JSON output. Test success without a slicer and nonzero exit on connection failure.

## 3. Offline profiles (parallel with section 2)

- [x] 3.1 Document verified macOS and Linux roots by slicer version. Support explicit roots and test absent installations.
- [x] 3.2 Implement the OrcaSlicer index with synthetic bundled and user fixtures. Keep Q2 and Q2C distinct.
- [x] 3.3 Implement the QIDI Studio index with independent fixtures for machine, process and filament presets.
- [x] 3.4 Resolve shared bases and child overrides. Test hidden bases, cycles, ambiguous names, missing parents and malformed JSON.
- [x] 3.5 Wire qidic profiles list to text and JSON. Verify stable ordering, duplicate names across slicers, zero network calls and unchanged fixture contents.

## 4. MCP and integration

- [x] 4.1 After 1.2, start the Rust MCP SDK over stdio with injected test services. Test initialization, EOF and protocol-only stdout.
- [x] 4.2 Register printer_status and profiles_list. Assert exact tool discovery and reject caller-supplied URLs, paths and commands.
- [x] 4.3 After 2.5 and 3.5, compare decoded CLI JSON and MCP results using the same fixed clock and fixtures.
- [x] 4.4 Inject sentinel keys, URL credentials and absolute paths. Assert no leaks across errors, stderr and tool responses.
- [x] 4.5 Document local builds, configuration, Codex and OpenCode setup. Smoke-test examples from a clean checkout.

## 5. Optional device verification (after section 4, explicit owner approval)

- [ ] 5.1 Record Q2 firmware version and compare read-only status with the printer display. Publish only sanitized observations.
- [x] 5.2 Inventory advertised Box objects and mark each field verified or unknown. Do not trigger feeding or drying.
- [x] 5.3 Check webcam discovery without fetching streams or images. Record availability without publishing endpoints.

[Sanitized hardware observations](../../../docs/box.md#hardware-observations)
