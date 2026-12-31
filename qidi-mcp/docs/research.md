# Implementation research

These recommendations come from public documentation. No Q2 Combo hardware
or installed slicer versions have been tested. The [CLI specification](../openspec/specs/cli/spec.md)
defines the current requirements.

## 1. Share read-only operations between the CLI and MCP

Use one Rust binary with independent printer and profile services. Map
`qidic status` and `qidic profiles list` to the same functions as the proposed
`printer_status` and `profiles_list` tools. Use the [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk)
for [stdio transport](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports).
Keep diagnostics on stderr. Test initialization, tool discovery and calls
through a child process with no printer or slicer installed.

## 2. Establish what the firmware exposes

[QIDI's Q2 repository](https://github.com/QIDITECH/QIDI_Q2) describes customized
Klipper and Moonraker components. Treat upstream APIs as candidates until
verified on a recorded firmware version. Use a user-configured base URL and
bounded timeouts. Avoid network scanning and arbitrary G-code tools.

| Request | Decision |
| --- | --- |
| [GET /server/info](https://moonraker.readthedocs.io/en/latest/external_api/server/) | Check Klipper connectivity and readiness before querying state. |
| [GET /printer/objects/list](https://moonraker.readthedocs.io/en/latest/external_api/printer/) | Discover available objects and chamber sensors. |
| GET /printer/objects/query | Request supported fields from print_stats, virtual_sdcard, extruder and heater_bed. |

Map [Klipper fields](https://www.klipper3d.org/Status_Reference.html) to typed results.
Keep missing progress distinct from 0%. Test partial responses, startup,
authentication failures and timeouts with a mock server.

[Q2 hardware specifications](https://qidi3d.com/products/qidi-q2) establish
Box and camera support. Slot occupancy, RFID, active filament, humidity
and drying telemetry remain unverified. Check the
[webcam list](https://moonraker.readthedocs.io/en/latest/external_api/webcams/)
for advertised URLs. Discovery should never fetch images automatically.
Keep hardware tests opt-in and remove credentials and device identifiers
from fixtures.

## 3. Read profiles offline

Build separate adapters for QIDI Studio and OrcaSlicer. Accept explicit
profile roots for tests and nonstandard installations. Verified macOS and
Linux root locations by slicer version are recorded in
[profile roots](profile-roots.md). Track slicer version, preset type, bundled
or user origin and source file internally. Avoid exposing absolute paths to
MCP clients.

The [OrcaSlicer index](https://github.com/OrcaSlicer/OrcaSlicer/blob/main/resources/profiles/Qidi.json)
lists Q2 and Q2C separately. Do not infer Q2C from the Combo bundle name.
Resolve [inheritance](https://github.com/OrcaSlicer/OrcaSlicer/wiki/how_to_create_profiles)
from base to child, including shared filament libraries. Hide non-selectable
bases from listings. Test overrides, cycles, missing parents, duplicate names
and malformed JSON with synthetic fixtures on macOS and Linux.

## 4. Gate slicing on version-specific tests

Check [QIDI Studio releases](https://github.com/QIDITECH/QIDIStudio/releases)
and [OrcaSlicer CLI source](https://github.com/OrcaSlicer/OrcaSlicer/blob/main/src/OrcaSlicer.cpp)
independently. Record supported flags and preset formats by version.
Before exposing slicing, run a small local model through each supported
version in an isolated output directory and verify the resulting file.
Keep upload and print initiation outside this operation.
