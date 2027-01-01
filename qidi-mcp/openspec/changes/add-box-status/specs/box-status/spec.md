## ADDED Requirements

### Requirement: Read-only discovery
The client SHALL query box_extras only when Klipper is ready and advertises the object.

#### Scenario: Missing object
- **WHEN** discovery omits box_extras
- **THEN** the service returns unavailable without a telemetry request

### Requirement: Shared Box reporting
The CLI and MCP SHALL expose equivalent typed readings without raw metadata.

#### Scenario: Unknown loaded slot
- **WHEN** the device reports slot16
- **THEN** both JSON interfaces report a null loaded slot and preserve valid sensor readings

#### Scenario: Untrusted MCP arguments
- **WHEN** the caller supplies an endpoint or command
- **THEN** box_status rejects the request before contacting the printer
