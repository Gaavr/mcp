# Offline profile comparison

`qidic profiles compare` and the MCP tool `profiles_compare` compare two
explicitly selected local presets offline. They read only the configured local
profile roots, resolve same-kind inheritance into effective values and report
typed per-key differences. All examples in this document use synthetic names,
paths and values.

Comparison never connects to a printer, accesses the network, starts QIDI
Studio, OrcaSlicer or any other subprocess, or modifies profile, configuration
or system files. The `[printer]` section is not consulted: a missing, invalid or
unreachable printer configuration does not block comparison, and comparison
never triggers printer status requests. See
[local configuration](configuration.md) and [profile roots](profile-roots.md)
for the configured root rules.

## Selector syntax

Each side is selected explicitly by slicer, preset kind, optional origin and
relative preset identity. Comparison never pairs presets by display name,
bundle name or model guess. Q2 and Q2C remain distinct identities, and `Combo`
is only a display or bundle name carried by a preset of an existing kind, not a
new kind or selector field.

### Command line

```sh
qidic profiles compare --config config.toml \
  --left-slicer qidi_studio --left-kind process --left-origin user \
  --left-id process/example-left \
  --right-slicer orca_slicer --right-kind process --right-origin user \
  --right-id process/example-right
```

| Flag pair | Values | Required |
| --- | --- | --- |
| `--left-slicer`, `--right-slicer` | `qidi_studio` or `orca_slicer` (aliases `qidi-studio`, `orca-slicer`) | yes |
| `--left-kind`, `--right-kind` | `machine`, `process` or `filament` | yes |
| `--left-origin`, `--right-origin` | `bundled` or `user` | no |
| `--left-id`, `--right-id` | Relative identity reported by `qidic profiles list` | yes |

Relative identities for user roots are relative paths inside the root, for
example `process/example-left` or `filament/example-filament`. Bundled roots
include the vendor directory in the identity, for example
`QIDIStudio/process/example-bundled` or
`OrcaSlicer/process/example-bundled`. Identities are always relative and never
absolute file paths.

Without an origin, a selector matches presets of either origin. With an
explicit origin, it matches only candidates of that origin; an explicit origin
therefore distinguishes a bundled preset from a user preset that has the same
slicer, kind and identity. Resolution examines all matching selectable presets
across all configured roots, including candidates that the listing index
collapses as duplicate identities. Exactly one selectable preset must match:
zero matches is an unknown-selection failure and more than one match, including
duplicate identities across roots or multiple matching roots of the same
origin, is an ambiguous-selection failure. Root order is not a precedence rule.

A preset is a hidden base when its top-level `instantiation` value is the JSON
boolean `false` or a string equal to `false` ignoring ASCII case. A missing or
`null` `instantiation`, boolean `true` or any other string is selectable. When
`instantiation` is neither a string nor a boolean, `parse_preset` emits the
listing diagnostic `preset instantiation must be a string or boolean` and
excludes the preset, so a selector matching only that preset fails with
`unknown profile selection`. Hidden bases are not selectable. For example, this
synthetic preset is a hidden base:

```json
{
  "type": "process",
  "name": "Example Hidden Base",
  "instantiation": "false",
  "layer_height": 0.2
}
```

Selecting a hidden base as the left side fails as an unknown-selection failure
with exit code `1` and the diagnostic:

```text
Error [preset]: left preset selection: unknown profile selection: hidden base is not selectable
```

### MCP tool

`profiles_compare` accepts only a `left` and a `right` selector:

```json
{
  "left": {
    "slicer": "qidi_studio",
    "kind": "process",
    "origin": "user",
    "id": "process/example-left"
  },
  "right": {
    "slicer": "orca_slicer",
    "kind": "process",
    "origin": "user",
    "id": "process/example-right"
  }
}
```

`slicer`, `kind` and `id` are required; `origin` is optional. Each selector
rejects unknown fields. The request rejects any caller-supplied root, path,
URL, command or configuration override with a tool error before any file
access. Profile locations come only from the server's local configuration file.

## Effective-value semantics

Selection delegates to the shared profile resolver. Inheritance resolves by
parent display name within the same slicer and preset kind across all
configured roots, including a shared filament library root. Cross-kind
inheritance is not supported: a parent name found only in another kind fails as
a missing parent. Hidden bases, defined under Selector syntax above, are not
selectable and cannot be either side of a comparison.

Only effective values are compared; raw parent files are never exposed or
diffed. The resolver first validates the inheritance graph and parses each
preset as a JSON object. A missing, cyclic, ambiguous or malformed parent chain
fails with a `preset` error for the affected side, with no merged values and no
partial result. Unrelated presets remain available through `profiles list`.

For a validated chain, presets are merged from the root base to the selected
child by following `inherits` links. Parent order is defined only by those
links; root order, origin, directory order and display order never contribute
parent values.

- A key present in a later preset overrides the earlier effective value; an
  omitted key retains the inherited value.
- Nested JSON objects merge recursively key by key.
- Scalars, `null`, arrays and mismatched types replace the earlier value whole.
- A child `null` overrides the inherited value and stays `null` unless a later
  preset overrides it. An omitted key never clears an inherited value, including
  an inherited `null`. A key absent from every ancestor remains missing.
- Arrays are atomic and order-preserving. A child array replaces the whole
  inherited array with no concatenation, index merging or element-wise object
  merging; an empty child array replaces a non-empty inherited array.

The top-level preset metadata keys `type`, `name`, `from`, `inherits`,
`instantiation`, `setting_id` and `filament_id` are excluded from every preset
in the chain because they identify, validate or index a preset rather than
configure it. All other keys, including unknown keys, are merged and compared.
Inside nested objects, keys with those names are ordinary values.

## Differences

Values are compared as typed data:

- Object key order is insignificant; changed keys are visited in sorted order.
- Array order is significant.
- Missing keys, `null` values, empty strings and empty arrays are distinct
  states.
- Numbers compare by numeric value; other scalar types must match.
- Only changed keys are reported, ordered by path, with their left and right
  states and values. Unchanged values and full raw configurations are omitted.

The synthetic example in the command-line section produces this text output by
default and with `--format text`:

```text
Left: QIDI Studio process user: Example Left [process/example-left]
Right: OrcaSlicer process user: Example Right [process/example-right]
Differences: 4
brim_width: 3 -> null
infill.pattern: "grid" -> "gyroid"
layer_height: 0.2 -> 0.28
tags: ["a","b"] -> ["b","a"]
```

`--json` and `--format json` print the same result as JSON:

```json
{
  "left": {
    "slicer": "qidi_studio",
    "kind": "process",
    "origin": "user",
    "id": "process/example-left",
    "name": "Example Left",
    "slicer_version": null
  },
  "right": {
    "slicer": "orca_slicer",
    "kind": "process",
    "origin": "user",
    "id": "process/example-right",
    "name": "Example Right",
    "slicer_version": null
  },
  "differences": [
    {
      "path": ["brim_width"],
      "left": { "state": "value", "value": 3 },
      "right": { "state": "null", "value": null }
    },
    {
      "path": ["infill", "pattern"],
      "left": { "state": "value", "value": "grid" },
      "right": { "state": "value", "value": "gyroid" }
    },
    {
      "path": ["layer_height"],
      "left": { "state": "value", "value": 0.2 },
      "right": { "state": "value", "value": 0.28 }
    },
    {
      "path": ["tags"],
      "left": { "state": "value", "value": ["a", "b"] },
      "right": { "state": "value", "value": ["b", "a"] }
    }
  ],
  "summary": {
    "difference_count": 4
  },
  "diagnostics": []
}
```

The JSON field contract is fixed and contains no other fields at any level:

- Top level: `left`, `right`, `differences`, `summary`, `diagnostics`.
- `left` and `right`: `slicer`, `kind`, `origin`, `id`, `name`,
  `slicer_version`. `slicer_version` is `null` when unknown.
- Each `differences` entry: `path` (array of key segments), `left`, `right`.
- Each difference side: `state` (`missing`, `null`, `empty_string`,
  `empty_array` or `value`) and `value`. `value` carries the JSON value only
  for state `value` and is `null` for all other states.
- `summary`: `difference_count`.
- Each `diagnostics` entry: `slicer`, `origin`, `kind`, `id`, `message`.

In text mode, nested path components are joined with `.`, so a nested key is
printed as `infill.pattern: <left> -> <right>` (the synthetic example above
shows `infill.pattern: "grid" -> "gyroid"`), and a top-level key is printed as
`layer_height: 0.2 -> 0.28`. In general, changed keys are printed as
`path: <left> -> <right>` with `<missing>`, `null`, `""` and `[]` for the
non-value states, followed by any diagnostic lines. Text output is written to
stdout as one block; diagnostic lines follow the difference lines in that same
stdout block, not on stderr, formatted as
`Diagnostic (<slicer> <kind> <origin> <id>): <message>`. A completed comparison
with no differences reports `Differences: 0` (text) or `difference_count: 0`
and an empty `differences` array (JSON).

## Privacy guarantees

Comparison output, diagnostics, errors, stderr and MCP responses omit absolute
profile paths, raw profile file contents, configuration contents and secrets.
Presets are identified only by slicer, kind, origin, relative identity and
display name. Error messages never expose the configured root path.

Preset selection and inheritance failures take one of two message shapes.
Selection failures identify only the affected side and the selection reason;
they omit slicer, kind, identity and origin. The selection message shape is
`<side> preset selection: <reason>`, written to CLI stderr as
`Error [preset]: <message>`. For example:

```text
Error [preset]: left preset selection: unknown profile selection
```

An ambiguous selection uses the same shape:

```text
left preset selection: ambiguous profile selection: 2 matching candidates
```

A hidden-base-only match uses the same selection shape with the reason
`unknown profile selection: hidden base is not selectable`.

Inheritance failures identify the affected side, slicer, kind and relative
identity, but omit origin. The message shape is
`<side> preset [<slicer> <kind> <id>]: <reason>`, for example:

```text
Error [preset]: left preset [qidi_studio process process/example-broken]: ...
```

Configuration errors, internal errors and the MCP request-shape rejection do
not follow either of those two preset message shapes:

- Configuration errors use kind `config_read` or `invalid_profile_config` and
  the CLI shape `Error [<kind>]: <message>` without the configured path or file
  contents. A missing or unreadable configuration file produces
  `Error [config_read]: could not read configuration file`, and an unparsable
  file produces `Error [config_read]: configuration file is not valid TOML`
  (reported by `ConfigFile::read_root`). Section validation problems use
  `invalid_profile_config`; see [local configuration](configuration.md).
- Internal errors use kind `internal` and the CLI shape
  `Error [internal]: <message>`, for example when comparison output cannot be
  serialized or written.
- An MCP request that is not exactly a `left` and `right` selector pair is
  rejected before any file access with a structured tool error whose `kind` is
  `preset` and whose `message` is `invalid comparison request: only left and right preset selectors are accepted` (produced by `decode_comparison_request`). This envelope uses the preset kind but
  neither the selection shape `<side> preset selection: <reason>` nor the
  inheritance shape `<side> preset [<slicer> <kind> <id>]: <reason>`. For
  example, an unknown request or selector field produces:

```json
{
  "kind": "preset",
  "message": "invalid comparison request: only left and right preset selectors are accepted"
}
```

Excluded top-level metadata, nearby files, symlink targets and configuration
content are never emitted in comparison output, diagnostics, stderr or MCP
responses. Unknown keys and nested keys are part of the effective diff and
their values are reported when they differ. MCP callers can supply only
selectors; roots, paths, URLs, commands and configuration overrides are rejected
before any file access.

## Exit behavior

- A completed comparison exits `0`, including when it reports one or more
  differences or zero differences. `profiles_compare` returns a structured
  result for the same cases.
- Configuration read or validation failures, unknown or ambiguous selection,
  hidden-base selection, and broken or malformed inheritance exit `1` for the
  CLI. A selector that matches only hidden bases fails as an unknown selection
  with `unknown profile selection: hidden base is not selectable`. Errors are
  written to stderr as `Error [<kind>]: <message>` with no partial comparison on
  stdout and no comparison JSON result. Relevant error kinds are `config_read`,
  `invalid_profile_config`, `preset` and `internal`; unknown and ambiguous
  selection and inheritance failures use `preset`.
- Over MCP the same failures return a structured tool error with `kind` and
  `message` fields and the server continues serving. An invalid comparison
  request shape is also rejected as a tool error, with kind `preset` and the
  message `invalid comparison request: only left and right preset selectors are accepted`. `qidic serve` starts even when the configuration file is missing
  or invalid; each tool call reports its own failure.

In both transports the shared library comparison handler, service and
in-process entry points return the same decoded result and diagnostics.
