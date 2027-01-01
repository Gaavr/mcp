# Local configuration

`qidic` reads one local TOML file. It never writes configuration files and
never exposes the file path or its contents to MCP clients.

## Choosing the file

The configuration path is resolved in this order:

1. `--config PATH` on `status`, `profiles list`, `profiles compare`, `doctor` or `serve`.
2. The `QIDIC_CONFIG` environment variable, when set to a non-empty value.
3. `qidic.toml` in the current working directory.

`--config` and `QIDIC_CONFIG` accept relative and absolute paths. For MCP
clients, pass an absolute path because the client's working directory may
differ from the shell's.

`/config.toml`, `.env*`, `/local/` and build outputs are ignored by git.
`qidic.toml` is ignored anywhere in the repository except the synthetic example
`qidi-mcp/examples/qidic.toml`. Prefer keeping a configuration that may contain
an API key outside the checkout.

## Structure

The file has two independent sections, `[printer]` and `[profiles]`. Unknown
keys inside these sections are rejected; unknown top-level tables are ignored.
Each service reads only its own section, so an invalid `[printer]` section does
not prevent `qidic profiles list` or `qidic profiles compare` from working, and
an invalid `[profiles]` section does not prevent `qidic status` from working.
A missing or unreadable file makes `qidic status`, `qidic profiles list` and
`qidic profiles compare` fail with `config_read`.
`qidic doctor` reports both sections independently as `ok` or `error` without
connecting to a printer or reading profiles; a missing, unreadable or malformed
file reports both sections `error` with `config_read`. See
[offline configuration doctor](doctor.md) for its report contract, exit
semantics, privacy guarantees and non-goals.
`qidic serve` starts even when the file is missing or invalid; each tool call
then reports `config_read`, or the section's validation error, in its result.

```toml
[printer]
base_url = "http://192.0.2.10:7125"
api_key = "replace-with-local-moonraker-key"
timeout_ms = 5000

[profiles]
qidi_studio_roots = [
  "/absolute/path/to/qidi/resources/profiles",
  "/absolute/path/to/QIDIStudio/user/default",
]
orca_slicer_roots = ["/absolute/path/to/OrcaSlicer/user/default"]
```

The address `192.0.2.10` is a documentation placeholder that is not routable.
Replace it with the local Moonraker address.

### `[printer]`

Required for `qidic status`, `qidic box` and the `printer_status` and `box_status` MCP tools.

| Key | Required | Default | Rules |
| --- | --- | --- | --- |
| `base_url` | yes | — | Absolute `http` or `https` URL with a host. Credentials, query strings, fragments and trailing slashes are handled as described below. |
| `api_key` | no | none | Non-empty when present. Sent as the `X-Api-Key` request header. |
| `timeout_ms` | no | `5000` | Integer from `1` to `60000`. Bounds the whole status operation, including all requests. |

The base URL is normalized by removing a trailing slash. A URL with a
username, password, query or fragment is rejected with
`invalid_printer_config`. A non-`http`/`https` scheme or a missing host is also
rejected. An empty `api_key` or a value with invalid header characters fails
with `invalid_printer_config`. The API key is redacted from debug output and
never appears in errors, stderr or MCP responses.

Requests are GET only, follow no redirects and use only the Moonraker routes
`/server/info`, `/printer/objects/list` and `/printer/objects/query`.

### `[profiles]`

Optional for `qidic status`; used by `qidic profiles list`, `qidic profiles
compare`, the `profiles_list` MCP tool and the `profiles_compare` MCP tool.

| Key | Required | Default | Rules |
| --- | --- | --- | --- |
| `qidi_studio_roots` | no | platform discovery | List of non-empty absolute paths. |
| `orca_slicer_roots` | no | platform discovery | List of non-empty absolute paths. |

A non-empty list replaces the automatic roots for that slicer only; the other
slicer keeps its automatic roots. Entries must be absolute paths. Paths that do
not exist are ignored, and a slicer with no existing roots contributes no
presets rather than an error. Relative paths fail with
`invalid_profile_config`. Automatic root locations by platform and slicer are
listed in [profile roots](profile-roots.md).

Bundled and user roots are distinguished by their directory layout, not by the
list position. See [profile roots](profile-roots.md) for the layouts and for
parent-resolution behavior when names collide.

`qidic profiles compare` and the `profiles_compare` MCP tool read presets from
these same configured roots and never accept root paths from the caller. The
`[printer]` section is not consulted, so an invalid printer configuration or an
unreachable printer does not affect comparison. See
[offline profile comparison](profile-comparison.md) for selector syntax,
effective-value semantics, output fields, privacy guarantees and exit behavior.

## Output and errors

`status`, `profiles list`, `profiles compare` and `doctor` print text by
default. `--json` is shorthand for `--format json`. JSON status keeps
unavailable measurements as `null` and zero as `0.0`. Profile listing JSON
includes a `presets` array and a `diagnostics` array. In text mode, listing
diagnostics are printed to stderr. `qidic doctor` always writes its complete
text or JSON report to stdout with empty stderr and exits `0` only when both
sections are `ok`; see [offline configuration doctor](doctor.md) for the fixed
field contract, exit semantics, privacy guarantees and non-goals. See
[offline profile comparison](profile-comparison.md) for comparison output fields,
exit behavior and privacy guarantees.

Errors go to stderr as `Error [<kind>]: <message>`, or as a JSON object with
`kind` and `message` fields when a tool fails over MCP. Error kinds are
`config_read`, `invalid_printer_config`, `invalid_profile_config`,
`connection`, `authentication`, `timeout`, `invalid_response`, `preset` and
`internal`.
