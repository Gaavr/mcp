## Context

The [implementation research](../../../docs/research.md) requires separate
QIDI Studio and OrcaSlicer adapters, explicit profile roots, inheritance
resolution from base to child including shared filament libraries, hidden
non-selectable bases and distinct Q2 and Q2C identities. The existing
read-only program already indexes local profiles and resolves inheritance for
listing. Comparison extends that profile service without depending on printer
status or any installed slicer.

This change is a planning artifact only. It adds no implementation, hardware
access or real-profile validation.

## Goals / Non-Goals

- Compare two explicitly selected resolved presets offline, within or across
  slicers, with typed deterministic differences.
- Keep comparison available through CLI and MCP with identical decoded data
  and strict privacy.
- Reuse existing roots, configuration, adapters and inheritance resolution.
- Out of scope: automatic pairing, curated key alias maps, profile migration or
  writing, slicing, printer access, network discovery, firmware claims and
  hardware tests.

## Decisions

### Separate comparison service

Add a pure comparison service in the Rust library that consumes already
resolved preset values. It must not hold a printer client or spawn a process.
CLI and MCP construct it lazily from the existing profile configuration, so a
printer configuration error cannot block comparison and comparison cannot
trigger status requests. Profile adapters remain the only code that reads
local profile files.

### Shared handler and in-process entry points

Both transports call one library-level comparison handler. The CLI
`profiles compare` entry point and the MCP `profiles_compare` tool entry point
accept their protocol input and output writers as parameters instead of
reading process arguments or standard streams directly; production wrappers
pass process input and streams, while tests invoke the same entry points
in-process with buffers and recording collaborators. Task 3.1 defines the
shared handler, the composition seam and these in-process entry signatures
before task 4.1 and task 4.2 wire the transports to them.

No process-launch boundary or spawn abstraction is added because production
comparison code has no process-launch call to observe. Tasks 3.2 and 4.3
verify absence of process spawning only through sentinel executable shims on
`PATH` and a static check that comparison modules contain no process-launch
call.

### Observable offline boundaries

Task 3.2 verifies three negative properties at explicit test boundaries
through the shared comparison service and its composition seam only, without
invoking the CLI or MCP entry points, with successful and failing comparisons
over minimal temporary synthetic presets (independent of the shared fixtures
in task 3.4). Task 4.3 repeats these observations through the CLI and MCP
comparison entry points after those entry points exist. Every synthetic
configuration used by these tests sets non-empty explicit root lists for both
slicers, and CLI and MCP child processes run with a synthetic `HOME` and
`XDG_CONFIG_HOME` inside their test temporary directories:

- Printer client construction is observed at the service composition seam by
  injecting a recording printer-client factory and printer-status observer into
  the same wiring used by CLI and MCP, alongside an invalid printer
  configuration and one pointing at a recording listener. Failure is any
  recorded construction or status call, or any comparison failure caused by
  printer configuration.
- Network attempts are observed by a local recording listener used as
  `printer.base_url` (and a recording proxy when proxy environment variables
  are set) that counts accepted connections and received bytes, including
  aborted requests. Failure is any connection, request, byte or retry.
- Process spawning is observed only by sentinel QIDI Studio and OrcaSlicer
  executable shims on `PATH` that create marker files if started, plus a
  static check that comparison modules contain no process-launch call.
  Failure is any marker file, remaining child process or process-launch call.
  The CLI and MCP test harness process that runs `qidic` itself is outside the
  comparison boundary.

Environment-dependent shims for `PATH` and proxy variables live in a dedicated
integration test binary that runs those tests single-threaded or behind a
serialized guard restoring the previous environment on drop. Only that guard
may mutate process environment (`std::env::set_var` is unsafe in edition
2024), no other test binary mutates process environment, and subprocess
assertions never leak into sibling tests. Child processes receive synthetic
`HOME`, `XDG_CONFIG_HOME` and `PATH` through their command environment without
mutating the parent test process.

### Explicit selectors

Each side is a selector containing slicer, preset kind and preset identity,
with optional origin (`bundled` or `user`). Resolution examines all matching
selectable presets across configured roots, not only entries retained after
the listing index collapses duplicate `(kind, origin, id)` identities across
roots; root order is not a precedence rule. There are two selector cases: a
selector with an explicit origin matches only candidates of that origin, so an
explicit origin distinguishes a bundled preset from a user preset with the
same slicer, kind and identity; a selector without an origin matches
candidates of either origin. Exactly one selectable preset must match; zero
matches is an unknown-selection error and multiple matches is an
ambiguous-selection error. That includes multiple matching roots of the same
origin even when an explicit origin is given, as well as duplicate identities
across roots that origin cannot disambiguate. Hidden bases are not selectable.
Origin-disambiguation testing for presets with identical slicer, kind and
identity constructs synthetic `ProfileRoot` values with explicit origins
through the existing `list_profiles_from_roots` seam, bypassing
`explicit_origin` path inference, because configured roots cannot produce that
state: `explicit_origin` infers `user` from a kind-named directory, while
bundled identities are prefixed by the vendor directory name and user
identities by the kind directory name. Configured-root selector tests keep
their existing root-inference behavior and duplicate-identity ambiguity cases.
Comparison never pairs presets by display name, bundle name or model guess, so
Q2 and Q2C remain distinct. Preset kinds remain the existing `machine`,
`process` and `filament` kinds. A Combo is only a display or bundle name
carried by a preset of one of those existing kinds, not a new preset kind or
selector field, and is selected by its normal slicer, kind, optional origin
and identity selector.

### Effective values only

Selection delegates to the existing inheritance resolver, including shared
filament bases and child overrides. The resolver matches parent references by
display name within the same slicer and preset kind across configured roots.
Cross-kind inheritance is not supported: the existing service does not resolve
`inherits` across kinds, and no verified upstream source in the research
establishes such semantics, so a parent name found only in another kind fails
as a missing parent rather than being reinterpreted. Only effective values are
compared; raw parent files are never exposed or diffed. A selected preset with
a missing, cyclic, ambiguous or malformed parent chain fails with a preset
diagnostic for that side; no best-effort partial result is returned. Unrelated
presets remain available through the existing listing operation.

### Effective-value merging

Existing graph validation and new value merging are separate steps. The
existing profile index resolves each `inherits` reference within the same
slicer and preset kind across configured roots and validates that the selected
preset and its ancestors parse as JSON objects and that the inheritance chain
has no missing, cyclic, ambiguous or invalid parent. It does not merge
settings. Comparison adds a value-merging step over that validated chain. The
merge never repairs or reinterprets a failed chain; a validation failure yields
the existing preset diagnostic with no merged values and no partial result.
Merging belongs to the profile resolution layer so the comparison service
still receives only resolved values and never reads files.

For a validated chain, apply presets from the root base to the selected child
by following `inherits` links to the base and merging in reverse order.
Parent order is defined only by those explicit links; root order, origin,
directory order and display order never contribute parent values. Each child
overrides its ancestors: a key present in a later preset replaces the earlier
effective value, while an omitted key retains the inherited value. Nested
JSON objects merge recursively. For any other value pair, including scalars,
nulls, arrays or mismatched types, the later value replaces the earlier value
whole.

The top-level preset metadata keys `type`, `name`, `from`, `inherits`,
`instantiation`, `setting_id` and `filament_id` are excluded at every node in
the chain because they identify, validate or index a preset rather than
configure it. All other keys, including unknown keys, are merged and compared;
inside nested objects, keys with those names are ordinary values.

Null and array handling is explicit:

- a child `null` is an explicit value that overrides the inherited value and
  remains `null` in the effective value unless a later preset overrides it;
- omitting a key does not clear an inherited value, including an inherited
  `null`; a key with no value in any ancestor remains missing;
- arrays are atomic and order-preserving: a child array replaces the entire
  inherited array without concatenation, index merging or element-wise object
  merging, and an empty child array replaces a non-empty inherited array.

Task 2.2 implements these merge rules over the validated chain. Tasks 2.3
through 2.6 test them with deterministic synthetic fixtures and synthetic
configurations with non-empty explicit roots for both slicers.

### Typed diff model

Values are compared as typed data:

- object key order is insignificant and keys are visited in sorted order;
- array order is significant;
- missing keys, null values and empty strings or arrays are distinct states;
- numbers compare by numeric value, and other scalar types must match;
- changed keys are sorted by path and carry left and right state and value.

The result contains left and right display metadata (slicer, kind, origin,
relative identity and recorded slicer version when known), changed entries
with summary counts, and diagnostics. It omits unchanged values and full raw
configurations. Ordering is stable across runs and platforms.

The JSON field contract is fixed and contains no other fields at any level:

- top level: `left`, `right`, `differences`, `summary`, `diagnostics`;
- `left` and `right`: `slicer`, `kind`, `origin`, `id`, `name`,
  `slicer_version` (nullable when unknown);
- each `differences` entry: `path` (array of key segments), `left`, `right`;
- each difference side: `state` (`missing`, `null`, `empty_string`,
  `empty_array` or `value`) and `value` (present JSON value for `value`, null
  otherwise);
- `summary`: `difference_count`;
- each `diagnostics` entry: `slicer`, `origin`, `kind`, `id`, `message`.

This contract is what task 4.1 asserts against before documentation in task
5.1.

### Shared interfaces and privacy

Shared synthetic fixtures are checked in as repository test data in a
non-profile directory, never configured as a profile root, together with one
checked-in synthetic configuration template that holds sentinel configuration
values and placeholder or marker root paths. Each consuming task copies the
checked-in fixture set unchanged into its own temporary directory and copies
the template into its own temporary configuration location, rewriting only
the root path fields to point at that task's temporary copy with non-empty
explicit root lists for both slicers, so tests cannot fall back to default
root discovery, write into real configured roots, write into the checked-in
set or depend on one shared mutable artifact. Sentinels are placed only in
never-emitted excluded top-level metadata keys (`type`, `from`,
`instantiation`, `setting_id`, `filament_id`), nearby files, symlink targets
and the configuration template, never in display `name`, selected fixture
file names or identities emitted as `id`, parent names used by broken-chain
fixtures, merged or compared effective values, or any other emitted field.
CLI and MCP child processes also run with a synthetic `HOME` and
`XDG_CONFIG_HOME` inside their test temporary directories. Only deterministic
synthetic data is used. No simulated macOS or Linux layout module is added;
platform root discovery is already covered by the existing root tests, while
comparison tests use explicit synthetic roots on the host platform.

`qidic profiles compare` and the MCP tool `profiles_compare` both call the same
library-level comparison handler and service, and both are reachable through
in-process entry points that accept input and output writers. CLI output
supports `text` and `json`; a completed comparison, including one with
differences, exits 0, while configuration, selection and preset failures exit
nonzero. MCP accepts only typed selectors and rejects caller-supplied roots,
paths, URLs, commands or configuration overrides before any file access.
Diagnostics reuse existing error kinds where possible and never contain
absolute paths, raw file contents, configuration contents or secrets.
Relative identities and display metadata identify presets.

## Risks / Trade-offs

- Slicer presets use different key vocabularies. Literal key comparison can
  show many differences for semantically similar settings; curated mappings
  are deliberately deferred to avoid unverified equivalence claims.
- Name-based inheritance can remain ambiguous across roots. Comparison
  reports this as a failure instead of choosing a parent.
- Large profiles can yield large diffs. Output includes changed keys and
  counts only, which bounds noise but hides unchanged values.
- Synthetic fixtures cannot establish that real slicer versions produce the
  same effective values. Verification with real installations remains outside
  this change.

## Migration Plan

No persistent state or file format changes. Existing commands, tools and
profile files are untouched. Implementation adds one subcommand and one MCP
tool and documents their selector and output semantics. Removing the feature
leaves local configuration and profiles unchanged.

## Open Questions

Should a later change add curated cross-slicer key mappings or optional paired
preset selection? Both require version-specific evidence from real slicers
and are intentionally excluded here. Which additional slicer version metadata
is available offline should be recorded during implementation without
exposing installation paths.
