## Context

`src/profiles.rs` already resolves one explicit `ProfileSelector`
(`slicer`, `kind`, optional `origin`, `id`) to an `EffectivePreset` with
merged effective values through `resolve_effective_preset`, excluding
top-level preset metadata keys and rejecting hidden bases and broken
inheritance chains. Effective comparison already defines the privacy
boundary: values are addressed by relative identity, errors use safe preset
labels, and absolute paths, raw file contents and configuration values never
appear. This change adds single-preset inspection on top of that resolution
without changing its semantics.

This is a planning artifact only. It adds no implementation, hardware access
or real-profile validation.

## Goals / Non-Goals

- Inspect one explicitly selected effective preset offline and read-only.
- Expose safe printing parameters only, validated by kind and type.
- Share one library handler and identical decoded data between CLI and MCP.
- Reuse existing roots, configuration, selector resolution and privacy
  filtering.
- Out of scope: raw effective dumps, arbitrary or unknown keys, string
  parameters, G-code, paths, preset editing, comparison changes, printer or
  network access and hardware tests.

## Decisions

### Reuse selector resolution and effective values

The inspection request carries only the existing `ProfileSelector`; profile
roots come from the local configuration file and never from MCP input.
Inspection calls the existing `resolve_effective_preset` resolution path, so
selector ambiguity, hidden-base rejection and inherited value merging keep
their existing behavior and diagnostics. No new inheritance or indexing code
is added.

### Per-kind allowlist with typed validation

Only top-level keys from a fixed per-kind allowlist are inspectable. Each key
declares its expected JSON type. Unlisted keys, nested objects, strings,
nulls and values of the wrong type are omitted silently; their key names and
values are never echoed in output, diagnostics or errors. The allowlist is
deliberately scalar and numeric:

| Kind | Allowed keys | Accepted value type |
| --- | --- | --- |
| `machine` | `nozzle_diameter` | finite positive number, or non-empty array of up to 16 finite positive numbers |
| `machine` | `printable_height` | finite positive number |
| `process` | `layer_height`, `initial_layer_print_height`, `line_width`, `sparse_infill_density`, `outer_wall_speed`, `inner_wall_speed`, `travel_speed` | finite non-negative number |
| `process` | `wall_loops` | non-negative integer |
| `process` | `support_enable` | boolean |
| `filament` | `filament_diameter` | finite positive number, or non-empty array of up to 16 finite positive numbers |
| `filament` | `nozzle_temperature`, `nozzle_temperature_initial_layer`, `bed_temperature`, `bed_temperature_initial_layer`, `fan_max_speed`, `fan_min_speed` | finite number, or non-empty array of up to 16 finite integers |
| `filament` | `filament_density`, `filament_flow_ratio`, `filament_cost` | finite non-negative number |
| `filament` | `filament_soluble` | boolean |

The allowlist excludes every string-valued key by design, so paths, URLs,
credentials, host names, file format templates and custom G-code cannot be
emitted even when present in resolved values. Numeric bounds and finiteness
prevent non-JSON-number artifacts in text rendering. Finiteness is enforced
by a typed numeric validator accepting `f64` rather than by inspecting
`serde_json::Value`, because `serde_json::Value` cannot represent non-finite
numbers: `Value::from(f64::NAN)` yields `Value::Null`, `Number::from_f64`
returns `None` for non-finite inputs and JSON parsing rejects them, so
effective-value fixtures can only exercise JSON-representable invalid values
and null omission. The validator's finiteness check remains a defensive
implementation check tested directly with `NaN` and infinities. The filtered
parameters are ordered by key deterministically.

### Reused privacy filtering

The service reuses the effective comparison privacy guarantees and diagnostic
style: the selected preset is reported with the comparison `PresetReference`
fields (including relative `id` and display `name`), top-level metadata keys
stay excluded by effective resolution, and diagnostics never include absolute
root or profile paths, raw profile contents, configuration values or
secrets. Because only allowlisted typed parameters are emitted, the result
never carries arbitrary strings or custom G-code even if they remain in the
resolved effective values.

### Shared offline service and composition

The inspection service is pure over a resolved `EffectivePreset`: it applies
the allowlist filter and builds the typed result without reading files,
holding a printer client, spawning a process or touching the network. A
shared library handler is used by both transports. The CLI and MCP entry
points accept input and output writers for in-process tests, and the
composition seam builds the inspection service from the configuration path
using the existing comparison composition path that never constructs a
printer client or consults printer configuration. The CLI adds
`qidic profiles get` with the same selector flags as comparison sides
(`--slicer`, `--kind`, optional `--origin`, `--id`), `--format text|json`
(default text) and `--json`; the MCP tool is named `profile_get` and accepts
only the selector.

### Fixed result field contract

The JSON result contains exactly `preset` and `parameters`:

- `preset` has `slicer`, `kind`, `origin`, `id`, `name` and `slicer_version`.
  Reusing `PresetReference` keeps `slicer_version` nullable and always
  present, serialized as JSON `null` when unknown, matching existing
  comparison JSON. `PresetSummary` and `resolve_effective_preset` provide no
  version source, so no non-null version is introduced and no unvalidated raw
  string is emitted; a separate inspection reference type is out of scope.
- `parameters` is an object mapping allowlisted keys to validated numbers,
  booleans or numeric arrays in sorted key order.

Completed inspection exits 0. Configuration, selector, inheritance and
output errors exit nonzero with privacy-safe `Error [kind]: message` stderr.
Text output prints deterministic preset metadata lines followed by sorted
`key: value` parameter lines using the same filtered values.

## Risks / Trade-offs

- Limiting output to a small allowlist hides some benign settings; this is
  intentional to guarantee no secret, path or G-code leakage and can be
  extended only by reviewed typed entries.
- Omitted parameters carry no per-key diagnostics, so callers know only the
  documented allowlist; this avoids echoing untrusted key names.
