# QIDI Box telemetry

Configure the [printer connection](configuration.md) and run one of these commands.

```sh
qidic box --config /path/to/config.toml
qidic box --config /path/to/config.toml --json
```

The MCP tool `box_status` takes an empty argument object and returns the same
data as JSON mode. Discovery and queries share one deadline. No commands
are sent to feed, dry, heat or print.

- `available` means the printer returned a boxes array. It can be true even
  when the array contains no online units. An unready printer or missing
  `box_extras` produces an unavailable result. Transport errors are failures.
- `boxes` preserves zero-based positions and omits explicitly offline entries.
  Unknown online state stays null. Temperature and target use degrees Celsius,
  humidity uses percent, and `dry_state` is a firmware code.
- `loaded_slot` accepts global slot names from slot0 through slot15.
  `auto_refill` accepts an array of integer slot IDs in the same range.
  Unknown formats return null. An empty list does not establish feature support.
- Slot indices are local (0–3). `inserted` and `filament_inserted` mirror
  separate firmware flags. They do not prove which spool is loaded.
  `rfid_state` preserves the numeric code and `from_rfid` mirrors the
  information source flag. Raw tag data and free-form metadata are omitted.

## Hardware observations

A read-only Q2 Combo check found one online unit and three offline placeholders
in `box_extras.boxes`. The separate `box485.box_count` returned zero.
CLI and MCP each reported four slots, temperature, humidity and heater target.
The firmware returned `slot16`, so the active slot remained unknown.
The meaning of nonzero drying and RFID states, nonempty refill mappings and
slot numbering on additional units remain unverified.

Moonraker advertised one enabled camera with snapshot and stream locations.
Neither location was fetched. The firmware version was reported as `?`.
A comparison against the printer display remains outstanding.
