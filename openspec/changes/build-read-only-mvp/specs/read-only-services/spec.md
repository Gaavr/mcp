## ADDED Requirements

### Requirement: Bounded status discovery
The status service SHALL use only GET requests to the configured Moonraker server for server info, object listing and object queries.

#### Scenario: Partial telemetry
- **WHEN** a ready printer reports zero progress and no chamber sensor
- **THEN** progress is zero and chamber temperature is unavailable

#### Scenario: Redirect
- **WHEN** the server returns a redirect
- **THEN** the service reports failure without contacting the redirect target

### Requirement: Independent profile indexing
The profile service SHALL index QIDI Studio and OrcaSlicer presets offline and isolate invalid inheritance chains.

#### Scenario: Broken parent chain
- **WHEN** one preset has a cyclic parent chain
- **THEN** the service reports the cycle and still lists unrelated valid presets

#### Scenario: Shared name
- **WHEN** two slicers contain presets with the same name
- **THEN** both entries retain their respective slicer identities

### Requirement: Shared read-only interface
The MCP server SHALL expose only printer_status and profiles_list with the same data as the corresponding CLI JSON output.

#### Scenario: Equivalent results
- **WHEN** both interfaces query the same fixed responses
- **THEN** their decoded result data match after transport envelopes are removed

### Requirement: Diagnostic privacy
Both interfaces SHALL omit secrets, URL credentials and absolute profile paths from diagnostics.

#### Scenario: Failed authentication
- **WHEN** a configured API key is rejected
- **THEN** the caller receives an authentication error without the key in output or logs
