## ADDED Requirements

### Requirement: Offline comparison only
The profile comparison operation SHALL read only configured local profile
roots and SHALL NOT connect to a printer, start or invoke a slicer or any
other subprocess, access the network, or modify profile, configuration or
system files.

#### Scenario: No printer or slicer executable
- **WHEN** both selected presets exist in configured local roots and no
  printer or slicer executable is reachable
- **THEN** the comparison completes successfully from local files

#### Scenario: No subprocess launch
- **WHEN** sentinel QIDI Studio and OrcaSlicer executables are reachable on
  `PATH`
- **THEN** no subprocess is launched and no marker file is created

#### Scenario: Read-only execution
- **WHEN** a comparison succeeds or fails
- **THEN** all compared profile files and their directory contents remain
  unchanged

#### Scenario: Synthetic test configuration
- **WHEN** service, CLI or MCP tests configure synthetic profile roots
- **THEN** every synthetic configuration sets non-empty explicit roots for
  both QIDI Studio and OrcaSlicer and CLI and MCP child processes run with a
  synthetic `HOME` and `XDG_CONFIG_HOME` inside the test temporary directory,
  never the operator's real roots

### Requirement: Explicit selector identity
Users and MCP callers SHALL select each side explicitly by slicer, preset kind
and preset identity; origin disambiguates duplicates over synthetic roots with
explicit origins. Selection SHALL examine all matching selectable presets
across configured roots, never resolving duplicates by root order or first
indexed entry. Configured roots retain existing origin inference. The
operation MUST NOT infer a counterpart from matching display names, slicer
bundle names or model families.

#### Scenario: Duplicate names across slicers
- **WHEN** QIDI Studio and OrcaSlicer both contain a process preset with the
  same display name, configured so one side is in a bundled root and the other
  side is in a user root, and the caller selects one on each side
- **THEN** the result identifies each side by its slicer and distinct origin
  rather than treating the names as the same identity

#### Scenario: Explicit origin over synthetic roots
- **WHEN** a test constructs synthetic `ProfileRoot` values with explicit
  origins through the existing `list_profiles_from_roots` seam, bypassing
  `explicit_origin`, holding a bundled preset and a user preset with the same
  slicer, kind and identity (a state configured roots cannot produce because
  `explicit_origin` infers `user` from a kind-named directory while bundled
  identities are vendor-directory-prefixed and user identities are
  kind-directory-prefixed)
- **THEN** a selector with an explicit origin matches only the candidate of
  that origin, while a selector without an origin fails as ambiguous, and
  configured-root selector tests retain existing root-inference behavior and
  duplicate-identity ambiguity cases

#### Scenario: Q2 and Q2C remain distinct
- **WHEN** one side is a Q2 machine preset and the other is a Q2C machine
  preset
- **THEN** the comparison keeps their identities distinct and does not infer
  Q2C from a Combo bundle name

#### Scenario: Duplicate identity across roots
- **WHEN** two configured roots for the same slicer contain selectable
  presets with the same kind, origin and relative identity
- **THEN** the selector fails with an ambiguous-selection error and produces
  no comparison

#### Scenario: Ambiguous or unknown selector
- **WHEN** a selector matches no selectable preset, or matches more than one
  preset across configured roots including duplicate identities
- **THEN** the operation returns a failure that distinguishes unknown from
  ambiguous selection and produces no partial comparison

### Requirement: Effective resolved values
Comparison SHALL use fully resolved effective preset values from base to
child, including overrides and shared filament bases in configured roots.
Parent resolution SHALL match within the same slicer and kind across all
configured roots. Hidden bases and presets with missing, cyclic or ambiguous
inheritance SHALL be rejected.

#### Scenario: Inherited override
- **WHEN** two presets differ in raw parent files but resolve to the same
  effective value for a key
- **THEN** that key is reported as equal

#### Scenario: Broken inheritance chain
- **WHEN** a selected preset has a missing parent, a cycle, an ambiguous
  parent or malformed JSON in its chain
- **THEN** the comparison fails with a diagnostic identifying the affected
  preset without exposing absolute file paths

#### Scenario: Shared filament library
- **WHEN** a filament preset inherits from a base filament preset supplied by
  a shared local library root for the same slicer
- **THEN** values contributed by that library participate in the effective
  comparison

#### Scenario: Effective merge semantics
- **WHEN** a selected preset's validated inheritance chain contains nested
  objects, a child null, a child array or top-level preset metadata keys
- **THEN** nested objects merge recursively, the child null and array replace
  inherited values whole without array merging or reordering, and top-level
  preset metadata keys are excluded while unknown keys remain values

#### Scenario: Cross-kind parent name
- **WHEN** a selected preset references a parent name that exists only in a
  different preset kind
- **THEN** the comparison fails with a missing-parent diagnostic instead of
  resolving the parent across kinds

### Requirement: Typed deterministic differences
The comparison result SHALL report changed keys with their left and right
values, distinguish missing keys from null and empty values, treat object key
order as insignificant and array order as significant, and order keys and
diagnostics deterministically.

#### Scenario: Missing versus empty
- **WHEN** the left preset omits a key and the right preset sets it to null or
  an empty string
- **THEN** the key is reported as different with distinct left and right states

#### Scenario: Array and object ordering
- **WHEN** two presets contain the same object keys in different orders and
  the same array elements in different orders
- **THEN** the object difference is equal and the array difference is reported

#### Scenario: Identical effective presets
- **WHEN** two selected presets resolve to equal effective values
- **THEN** the result reports no differences and includes zero difference
  counts

### Requirement: Shared CLI and MCP operation
`qidic profiles compare` and the MCP tool `profiles_compare` SHALL share one
library comparison handler and service and return identical decoded data and
diagnostics. Both SHALL expose in-process entry points accepting input and
output writers. The CLI SHALL support text and JSON output, exit 0 on
completed comparisons including differences, and exit nonzero on errors. The
MCP tool SHALL accept only selectors and reject caller-supplied locations or
overrides.

#### Scenario: Equivalent results
- **WHEN** the CLI and MCP interfaces compare the same selected presets using
  the shared synthetic fixture set and the checked-in configuration template
  copied unchanged into each test's own temporary fixture directory, with only
  the template root path fields rewritten to point at that temporary copy with
  non-empty explicit roots for both slicers
- **THEN** their decoded comparison results, difference ordering and
  diagnostics match

#### Scenario: Differences are not failures
- **WHEN** a valid comparison finds one or more differing keys through the CLI
- **THEN** the command prints the differences and exits with code 0

#### Scenario: Caller-supplied location
- **WHEN** an MCP caller includes a root path, URL, command or configuration
  override in a comparison request
- **THEN** the call is rejected without reading or executing the supplied
  value

#### Scenario: In-process entry points
- **WHEN** tests invoke the CLI or MCP comparison entry point in process
- **THEN** the entry point accepts protocol input and output writers without
  reading process arguments or standard streams

### Requirement: Fixed JSON result fields
CLI JSON output SHALL contain only the `left`, `right`, `differences`,
`summary` and `diagnostics` fields with the exact nested fields fixed by the
design contract, and SHALL NOT include transport envelopes or undocumented
fields.

#### Scenario: Only documented fields
- **WHEN** the CLI prints a completed comparison as JSON
- **THEN** the top-level and nested keys match the design field contract
  exactly and contain no sentinel values

### Requirement: Private diagnostics and output
Comparison output, errors, diagnostics and stderr SHALL omit absolute profile
paths, raw file contents, configuration contents and secrets. Presets SHALL be
identified by display metadata, slicer, kind, origin and relative identity
only.

#### Scenario: Malformed profile
- **WHEN** a selected preset file is malformed JSON
- **THEN** the caller receives a structured diagnostic without the absolute
  file path or full file contents

#### Scenario: Injected sentinel values in shared synthetic fixture roots
- **WHEN** the shared synthetic fixture set used by service, CLI and MCP
  tests, copied unchanged into test-owned temporary directories and configured
  only through the checked-in configuration template copied and rewritten
  there with non-empty explicit roots for both slicers and never the
  operator's real configured roots, contains sentinel absolute paths, nearby
  files, configuration values and secret-like values only in never-emitted
  excluded top-level metadata keys (`type`, `from`, `instantiation`,
  `setting_id`, `filament_id`), nearby files, symlink targets and the
  configuration template, and never in display `name`, selected fixture file
  names or emitted identities, broken-chain parent names, merged or compared
  effective values, or any other emitted field
- **THEN** no sentinel value appears in comparison output, diagnostics, stderr
  or MCP responses
