## Context

Q2 firmware reports contradictory device counts across objects.

## Goals / Non-Goals

Report observed telemetry without controlling hardware or inferring spool identity.

## Decisions

Use the existing bounded Moonraker GET client. Query only boxes, loaded_slot
and auto_refill after discovering box_extras. Map fields into a shared model.
Preserve unknown values and exclude raw metadata.

## Risks / Trade-offs

Additional units may use a different numbering scheme. Only one online unit
has been verified. See [field observations](../../../docs/box.md).
