## ADDED Requirements

### Requirement: Offline single-preset inspection
The profile inspection operation SHALL read only configured local profile
roots and SHALL NOT construct a printer client, connect to a printer or
network, start or invoke a slicer or other process, or modify profile,
configuration or system files.

#### Scenario: No printer or slicer executable
- **WHEN** the selected preset exists in configured local roots and no
  printer or slicer executable is reachable
- **THEN** the inspection completes successfully from local files

#### Scenario: No subprocess launch
- **WHEN** the inspection service is constructed through the configuration-path
  composition seam with the recording collaborators and sentinel QIDI Studio
  and OrcaSlicer `PATH` shim executables, and an inspection runs over
  synthetic fixtures
- **THEN** no printer client is constructed and no printer-status call is
  made, no sentinel executable shim creates a marker file, and the static
  check finds no process-launch call in the inspection modules
- **AND** `PATH` and `HOME`/`XDG_CONFIG_HOME` mutation stays confined to the
  existing single dedicated serialized integration test binary, and the test
  harness spawn of a CLI child process is outside the measured inspection
  boundary

#### Scenario: Read-only execution
- **WHEN** an inspection succeeds or fails
- **THEN** all profile files and directory contents remain unchanged

#### Scenario: Synthetic test configuration
- **WHEN** service, CLI or MCP tests run inspection
- **THEN** tests use synthetic fixtures in test-owned temporary directories,
  synthetic configurations with non-empty explicit roots for both slicers,
  and synthetic `HOME` and `XDG_CONFIG_HOME` for child processes, never the
  operator's real profile roots

### Requirement: Explicit selector resolution
The operation SHALL select exactly one preset using the existing
`ProfileSelector` fields (`slicer`, `kind`, optional `origin`, `id`) and the
existing `resolve_effective_preset` resolution, scanning all matching
selectable candidates across configured roots. It MUST NOT infer a preset
from display names, bundle names or model families.

#### Scenario: Single effective preset
- **WHEN** a selector matches exactly one selectable preset with a valid
  inheritance chain
- **THEN** the result reports that preset and its filtered parameters

#### Scenario: Unknown, ambiguous or hidden selection
- **WHEN** a selector matches no selectable preset, matches multiple
  candidates, or matches only a hidden base
- **THEN** the operation fails with the existing structured selection error
  and produces no partial parameters

#### Scenario: Broken inheritance chain
- **WHEN** the selected preset has a missing, cyclic, ambiguous or malformed
  parent chain
- **THEN** the operation fails with a privacy-safe preset diagnostic and
  produces no partial parameters

### Requirement: Safe typed printing parameters
Inspection SHALL emit only top-level parameters from a fixed per-kind
allowlist of safe printing parameters and SHALL validate each value's type.
Unlisted keys and values of unexpected type or shape SHALL be omitted
silently without echoing their names or values.

#### Scenario: Kind-specific allowlist
- **WHEN** the selected preset kind is `machine`, `process` or `filament`
- **THEN** only keys in the fixed allowlist for that kind are eligible:
  `machine` allows `nozzle_diameter` (finite positive number or non-empty
  array of up to 16 finite positive numbers) and `printable_height` (finite
  positive number); `process` allows `layer_height`,
  `initial_layer_print_height`, `line_width`, `sparse_infill_density`,
  `outer_wall_speed`, `inner_wall_speed` and `travel_speed` (finite
  non-negative numbers), `wall_loops` (non-negative integer) and
  `support_enable` (boolean); `filament` allows `filament_diameter` (finite
  positive number or non-empty array of up to 16 finite positive numbers),
  `nozzle_temperature`, `nozzle_temperature_initial_layer`, `bed_temperature`,
  `bed_temperature_initial_layer`, `fan_max_speed` and `fan_min_speed`
  (finite number or non-empty array of up to 16 finite integers),
  `filament_density`, `filament_flow_ratio` and `filament_cost` (finite
  non-negative numbers) and `filament_soluble` (boolean)

#### Scenario: Kind-specific allowlist filtering
- **WHEN** effective values contain allowed keys for the selected kind and
  allowed keys belonging only to another kind
- **THEN** only keys allowed for the selected kind are emitted

#### Scenario: Unlisted and string values are omitted
- **WHEN** effective values contain custom keys, string-valued parameters,
  absolute paths, URLs, credentials or custom G-code
- **THEN** none of those keys or values appear in parameters, output,
  diagnostics or errors

#### Scenario: Typed validation
- **WHEN** an allowlisted key holds a wrong type, a negative value where
  prohibited, or an array with non-numeric, empty or overlong elements
- **THEN** that key is omitted without echoing the rejected value and other
  valid parameters are still emitted

#### Scenario: Non-finite numeric validation
- **WHEN** a typed numeric validator accepting `f64` receives `NaN`, positive
  infinity or negative infinity
- **THEN** it rejects the value independently of null omission, retaining the
  defensive finiteness check
- **AND** because `serde_json::Value` cannot represent non-finite numbers
  (`Value::from(f64::NAN)` yields `Value::Null`, `Number::from_f64` returns
  `None` for non-finite inputs and JSON parsing rejects them), effective-value
  fixtures cover only JSON-representable invalid values and null omission

#### Scenario: Deterministic ordering
- **WHEN** multiple allowlisted parameters are present
- **THEN** parameters are emitted in sorted key order

### Requirement: Reused privacy filtering
Inspection SHALL reuse the effective comparison privacy boundary: selected
presets are identified by slicer, kind, origin, relative identity and
display name only, and effective resolution keeps top-level metadata keys
excluded. Output, diagnostics and errors SHALL NOT contain absolute profile
or configuration paths, raw profile contents, configuration values or
secrets.

#### Scenario: Sentinels in excluded and unlisted values
- **WHEN** synthetic fixture roots and configuration contain sentinel
  absolute paths, secrets and custom G-code in excluded metadata, unlisted
  keys, string parameters and nearby files
- **THEN** no sentinel appears in service results, CLI or MCP output,
  diagnostics or stderr

### Requirement: Shared CLI and MCP operation
`qidic profiles get` and the MCP tool `profile_get` SHALL share one library
inspection handler and service and return identical decoded data and errors.
Both SHALL expose in-process entry points accepting input and output writers.
The CLI SHALL exit 0 on completed inspection and nonzero on errors; the MCP
tool SHALL accept only selector fields.

#### Scenario: Equivalent results
- **WHEN** CLI and MCP inspect the same synthetic preset through the shared
  fixture set at `tests/fixtures/offline-profile-inspection/` and its
  checked-in configuration template
  `tests/fixtures/offline-profile-inspection/config.toml.template` copied
  into each test's temporary directory with only root path fields rewritten,
  with sentinels placed in excluded metadata, unlisted keys, string-valued
  allowlisted keys and nearby files but never in the emitted `name` or `id`
  fields
- **THEN** their decoded preset metadata, parameters and ordering match

#### Scenario: Caller-supplied location
- **WHEN** an MCP caller supplies a root path, URL, command or configuration
  override
- **THEN** the call is rejected before reading or executing the value

#### Scenario: Output and exit status
- **WHEN** inspection completes for a valid selector
- **THEN** the CLI prints the filtered preset in text or JSON and exits 0;
  when configuration or selection fails it prints a privacy-safe error to
  stderr and exits nonzero

### Requirement: Fixed JSON result fields
CLI JSON output and MCP structured results SHALL contain only the `preset`
and `parameters` top-level fields, where `preset` contains `slicer`, `kind`,
`origin`, `id`, `name` and `slicer_version` and `parameters` contains only
validated allowlisted keys with typed values. No transport envelopes or
undocumented fields SHALL appear.

#### Scenario: Nullable slicer version
- **WHEN** the result is serialized using the reused `PresetReference` and
  the slicer version is unknown
- **THEN** `preset.slicer_version` is present and equals JSON `null`,
  preserving existing `PresetReference` serialization and the comparison JSON
  contract, with no non-null version source, unvalidated raw string or
  separate inspection reference type introduced

#### Scenario: Only documented fields
- **WHEN** the CLI or MCP prints a completed inspection as JSON
- **THEN** the top-level and nested keys match the fixed field contract
  exactly, `preset.slicer_version` is present as JSON `null` when unknown, and
  the output contains no sentinel values
