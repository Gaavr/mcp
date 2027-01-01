# MCP client setup: Codex and OpenCode

`qidic serve` speaks MCP over stdio. stdout carries protocol messages only;
startup and error diagnostics go to stderr. The server exposes four tools:

- `box_status` reports [QIDI Box telemetry](box.md) like `qidic box --json`.
- `printer_status` returns the same typed status as `qidic status --json`.
- `profiles_list` returns the same profile listing as
  `qidic profiles list --json`.
- `profiles_compare` compares two explicitly selected local presets offline
  and returns the same typed result as `qidic profiles compare --json`.

`printer_status`, `box_status` and `profiles_list` take no arguments. Any argument is
rejected with a tool error. `profiles_compare` accepts only `left` and `right`
selectors with `slicer`, `kind`, optional `origin` and `id`. MCP callers
cannot supply profile roots, paths, URLs, commands or configuration overrides;
unknown fields are rejected with a tool error before any file access.

## Before configuring a client

1. Build the release binary from the repository:

   ```sh
   cargo build --locked --release
   ```

2. Create a local configuration file, preferably outside the checkout, such as
   `/absolute/path/to/qidic.toml`. Inside the repository, `qidic.toml` is
   ignored by git at any path except the synthetic example
   `qidi-mcp/examples/qidic.toml`; `/config.toml`, `.env*` and `/local/` are
   ignored too. See [configuration](configuration.md).
3. Check the binary with the configuration before connecting a client:

   ```sh
   /absolute/path/to/qidi-mcp/target/release/qidic profiles list --config /absolute/path/to/qidic.toml
   ```

Use absolute paths for both the binary and the configuration file. Clients may
start the process from a different working directory. Keep the configuration
file readable only by your user if it contains an API key.

## Codex

Add this to `~/.codex/config.toml`, replacing the paths:

```toml
[mcp_servers.qidic]
command = "/absolute/path/to/qidi-mcp/target/release/qidic"
args = ["serve", "--config", "/absolute/path/to/qidic.toml"]
```

The same snippet is available as [examples/codex.toml](../examples/codex.toml).
Restart Codex after editing the file, then confirm that `qidic` is listed and
that its four tools appear. If your Codex version asks for approval per tool,
allow `printer_status`, `box_status`, `profiles_list` and `profiles_compare`; no other tools
are registered.

To check the server without Codex, send an MCP `initialize` request on stdin
and close stdin; the process exits cleanly on EOF:

```sh
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"smoke","version":"0.1.0"}}}' \
  | /absolute/path/to/qidi-mcp/target/release/qidic serve --config /absolute/path/to/qidic.toml
```

The only stdout line is the JSON-RPC response. The startup notice is written to
stderr.

## OpenCode

Add a local MCP entry to `~/.config/opencode/opencode.json` (or your
`OPENCODE_CONFIG` file), replacing the paths:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "qidic": {
      "type": "local",
      "command": [
        "/absolute/path/to/qidi-mcp/target/release/qidic",
        "serve",
        "--config",
        "/absolute/path/to/qidic.toml"
      ],
      "enabled": true
    }
  }
}
```

The same snippet is available as [examples/opencode.json](../examples/opencode.json).
Merge the `mcp` object into an existing configuration instead of overwriting
other entries. Restart OpenCode, then check that the `qidic` MCP server shows
`printer_status`, `box_status`, `profiles_list` and `profiles_compare`.

## Privacy and read-only behavior

- Profile responses contain display fields and relative identities only; they
  omit raw preset configuration and absolute paths.
- Printer responses contain readiness, progress and temperatures only.
- Errors from both clients never include the API key. The configured API key
  and URL credentials are not echoed in stderr or tool results.
- The server only reads local files and makes GET requests to the configured
  Moonraker URL. It never writes profiles, sends printer commands or fetches
  webcam images.
