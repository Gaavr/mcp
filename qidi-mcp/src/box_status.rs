//! Read-only QIDI Box telemetry parsed from Moonraker `result.status`.
//!
//! The parser reads only the observed `box_extras` fields: loaded slot,
//! auto-refill slot list, and per-box temperature, humidity, target, drying
//! and slot flags. Missing or malformed values stay `None` and serialize as
//! `null`. Arbitrary strings, metadata and raw firmware payloads are never
//! copied into the typed model, and numeric drying or RFID codes are kept as
//! integers without interpretation.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const BOX_SLOT_COUNT: u8 = 16;
const SLOTS_PER_BOX: u8 = 4;

/// Typed read-only QIDI Box status.
///
/// `available` means the printer reported a `box_extras.boxes` array, not that
/// a box is currently online. Offline box placeholders are omitted while the
/// original array index is retained on each remaining box.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BoxStatus {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub loaded_slot: Option<u8>,
    #[serde(default)]
    pub auto_refill: Option<Vec<u8>>,
    #[serde(default)]
    pub boxes: Vec<BoxInfo>,
}

/// One online QIDI Box and its slot-level telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BoxInfo {
    pub index: u8,
    #[serde(default)]
    pub online: Option<bool>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub humidity: Option<f64>,
    #[serde(default)]
    pub target: Option<f64>,
    #[serde(default)]
    pub dry_state: Option<i64>,
    #[serde(default)]
    pub slots: Vec<Slot>,
}

/// One filament slot inside a QIDI Box.
///
/// Numeric drying and RFID state codes are exposed as-is without mapping to
/// display strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Slot {
    pub index: u8,
    #[serde(default)]
    pub inserted: Option<bool>,
    #[serde(default)]
    pub filament_inserted: Option<bool>,
    #[serde(default)]
    pub rfid_state: Option<i64>,
    #[serde(default)]
    pub from_rfid: Option<bool>,
}

/// Parse a Moonraker query `result.status` object into [`BoxStatus`].
///
/// Only `status.box_extras` is inspected. Unknown or missing fields become
/// `None`, non-array `boxes` makes the status unavailable, and no other status
/// objects (such as `box485`) can infer a box count.
pub fn parse(status: &Value) -> BoxStatus {
    let Some(extras) = status.get("box_extras").and_then(Value::as_object) else {
        return BoxStatus::default();
    };

    let boxes_value = extras.get("boxes");
    let available = boxes_value.is_some_and(Value::is_array);

    BoxStatus {
        available,
        loaded_slot: parse_loaded_slot(extras.get("loaded_slot")),
        auto_refill: parse_auto_refill(extras.get("auto_refill")),
        boxes: if available {
            boxes_value.map(parse_boxes).unwrap_or_default()
        } else {
            Vec::new()
        },
    }
}

fn parse_loaded_slot(value: Option<&Value>) -> Option<u8> {
    let text = value?.as_str()?;
    let digits = text.strip_prefix("slot")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number: u16 = digits.parse().ok()?;
    (number < u16::from(BOX_SLOT_COUNT)).then_some(number as u8)
}

fn parse_auto_refill(value: Option<&Value>) -> Option<Vec<u8>> {
    let entries = value?.as_array()?;
    let mut slots = Vec::with_capacity(entries.len());
    for entry in entries {
        slots.push(parse_slot_id(entry)?);
    }
    Some(slots)
}

fn parse_slot_id(value: &Value) -> Option<u8> {
    let number = value.as_u64()?;
    u8::try_from(number).ok().filter(|id| *id < BOX_SLOT_COUNT)
}

fn parse_boxes(value: &Value) -> Vec<BoxInfo> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut boxes = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        let Ok(index) = u8::try_from(position) else {
            continue;
        };
        let Some(object) = entry.as_object() else {
            continue;
        };
        let online = parse_flag(object.get("is_online"));
        if online == Some(false) {
            continue;
        }
        boxes.push(BoxInfo {
            index,
            online,
            temperature: parse_f64(object.get("aht20_temp")),
            humidity: parse_f64(object.get("aht20_humidity")),
            target: parse_f64(object.get("box_target_temp")),
            dry_state: parse_i64(object.get("dry_state")),
            slots: parse_slots(object),
        });
    }
    boxes
}

fn parse_slots(box_data: &Map<String, Value>) -> Vec<Slot> {
    let Some(entries) = box_data.get("slots").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut slots = Vec::new();
    for entry in entries {
        let Some(object) = entry.as_object() else {
            continue;
        };
        let Some(index) = object.get("index").and_then(parse_slot_id) else {
            continue;
        };
        if index >= SLOTS_PER_BOX {
            // Observed slot indices are local to the box (0..3); the global
            // loaded slot range is checked separately.
            continue;
        }
        slots.push(Slot {
            index,
            inserted: parse_flag(box_data.get(&format!("box_inserted_{index}"))),
            filament_inserted: parse_flag(box_data.get(&format!("filament_inserted_{index}"))),
            rfid_state: parse_i64(object.get("read_rfid_state")),
            from_rfid: parse_flag(object.get("info_from_rfid")),
        });
    }
    slots
}

fn parse_flag(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_u64()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        _ => None,
    }
}

fn parse_f64(value: Option<&Value>) -> Option<f64> {
    value?.as_f64().filter(|number| number.is_finite())
}

fn parse_i64(value: Option<&Value>) -> Option<i64> {
    value?.as_i64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn observed_status() -> Value {
        json!({
            "print_stats": {"state": "standby"},
            "box_extras": {
                "loaded_slot": "slot16",
                "auto_refill": [],
                "boxes": [
                    {
                        "is_online": 1,
                        "aht20_temp": 24.48,
                        "aht20_humidity": 31,
                        "box_target_temp": 0,
                        "dry_state": 0,
                        "box_inserted_0": 1,
                        "box_inserted_1": 0,
                        "box_inserted_2": 1,
                        "box_inserted_3": 0,
                        "filament_inserted_0": 0,
                        "filament_inserted_1": 1,
                        "filament_inserted_2": 0,
                        "filament_inserted_3": 1,
                        "slots": [
                            {"index": 0, "info_from_rfid": 0, "read_rfid_state": 0},
                            {"index": 1, "info_from_rfid": 1, "read_rfid_state": 2},
                            {"index": 2, "info_from_rfid": 0, "read_rfid_state": 0},
                            {"index": 3, "info_from_rfid": 1, "read_rfid_state": 3}
                        ]
                    },
                    {"is_online": 0},
                    {"is_online": 0, "aht20_temp": 99.0},
                    {"is_online": 0}
                ]
            }
        })
    }

    #[test]
    fn normal_parses_observed_telemetry() {
        let status = parse(&observed_status());

        assert!(status.available);
        assert_eq!(status.loaded_slot, None);
        assert_eq!(status.auto_refill, Some(Vec::new()));
        assert_eq!(status.boxes.len(), 1);

        let box_info = &status.boxes[0];
        assert_eq!(box_info.index, 0);
        assert_eq!(box_info.online, Some(true));
        assert_eq!(box_info.temperature, Some(24.48));
        assert_eq!(box_info.humidity, Some(31.0));
        assert_eq!(box_info.target, Some(0.0));
        assert_eq!(box_info.dry_state, Some(0));
        assert_eq!(
            box_info.slots,
            vec![
                Slot {
                    index: 0,
                    inserted: Some(true),
                    filament_inserted: Some(false),
                    rfid_state: Some(0),
                    from_rfid: Some(false),
                },
                Slot {
                    index: 1,
                    inserted: Some(false),
                    filament_inserted: Some(true),
                    rfid_state: Some(2),
                    from_rfid: Some(true),
                },
                Slot {
                    index: 2,
                    inserted: Some(true),
                    filament_inserted: Some(false),
                    rfid_state: Some(0),
                    from_rfid: Some(false),
                },
                Slot {
                    index: 3,
                    inserted: Some(false),
                    filament_inserted: Some(true),
                    rfid_state: Some(3),
                    from_rfid: Some(true),
                },
            ]
        );

        assert_eq!(
            serde_json::to_value(&status).expect("serialize box status"),
            json!({
                "available": true,
                "loaded_slot": null,
                "auto_refill": [],
                "boxes": [
                    {
                        "index": 0,
                        "online": true,
                        "temperature": 24.48,
                        "humidity": 31.0,
                        "target": 0.0,
                        "dry_state": 0,
                        "slots": [
                            {
                                "index": 0,
                                "inserted": true,
                                "filament_inserted": false,
                                "rfid_state": 0,
                                "from_rfid": false
                            },
                            {
                                "index": 1,
                                "inserted": false,
                                "filament_inserted": true,
                                "rfid_state": 2,
                                "from_rfid": true
                            },
                            {
                                "index": 2,
                                "inserted": true,
                                "filament_inserted": false,
                                "rfid_state": 0,
                                "from_rfid": false
                            },
                            {
                                "index": 3,
                                "inserted": false,
                                "filament_inserted": true,
                                "rfid_state": 3,
                                "from_rfid": true
                            }
                        ]
                    }
                ]
            })
        );
    }

    #[test]
    fn partial_data_keeps_known_values_and_nulls_unknowns() {
        let status = parse(&json!({
            "box_extras": {
                "loaded_slot": "slot3",
                "boxes": [
                    {"is_online": 0, "aht20_temp": 60.0},
                    {
                        "is_online": 1,
                        "aht20_temp": 21.5,
                        "slots": [
                            {"index": 1, "info_from_rfid": "yes", "read_rfid_state": 7},
                            {"index": 2, "info_from_rfid": 1}
                        ]
                    },
                    {
                        "is_online": 1,
                        "aht20_temp": "warm",
                        "dry_state": -2
                    },
                    {
                        "aht20_humidity": 40
                    }
                ]
            }
        }));

        assert!(status.available);
        assert_eq!(status.loaded_slot, Some(3));
        assert_eq!(status.auto_refill, None);
        assert_eq!(status.boxes.len(), 3);

        let second = &status.boxes[0];
        assert_eq!(second.index, 1);
        assert_eq!(second.online, Some(true));
        assert_eq!(second.temperature, Some(21.5));
        assert_eq!(second.humidity, None);
        assert_eq!(second.target, None);
        assert_eq!(second.dry_state, None);
        assert_eq!(
            second.slots,
            vec![
                Slot {
                    index: 1,
                    inserted: None,
                    filament_inserted: None,
                    rfid_state: Some(7),
                    from_rfid: None,
                },
                Slot {
                    index: 2,
                    inserted: None,
                    filament_inserted: None,
                    rfid_state: None,
                    from_rfid: Some(true),
                },
            ]
        );

        let third = &status.boxes[1];
        assert_eq!(third.index, 2);
        assert_eq!(third.online, Some(true));
        assert_eq!(third.temperature, None);
        assert_eq!(third.dry_state, Some(-2));
        assert!(third.slots.is_empty());

        let fourth = &status.boxes[2];
        assert_eq!(fourth.index, 3);
        assert_eq!(fourth.online, None);
        assert_eq!(fourth.humidity, Some(40.0));
        assert!(fourth.slots.is_empty());

        let serialized = serde_json::to_value(&status).expect("serialize partial status");
        assert_eq!(serialized["loaded_slot"], 3);
        assert_eq!(serialized["auto_refill"], Value::Null);
        assert_eq!(serialized["boxes"][0]["rfid_state"], Value::Null);
        assert_eq!(serialized["boxes"][0]["slots"][0]["from_rfid"], Value::Null);
    }

    #[test]
    fn missing_or_unsupported_data_returns_default() {
        let default_status = BoxStatus::default();
        for status in [
            json!({}),
            json!(null),
            json!([]),
            json!({"box_extras": null}),
            json!({"box_extras": []}),
            json!({"box_extras": {"loaded_slot": "slot2"}}),
            json!({"box_extras": {"boxes": null}}),
            json!({"box_extras": {"boxes": {}}}),
            json!({"box_extras": {"boxes": "unsupported"}}),
            json!({"box485": {"box_count": 4}}),
        ] {
            let mut expected = default_status.clone();
            if status.pointer("/box_extras/loaded_slot").is_some() {
                expected.loaded_slot = Some(2);
            }
            assert_eq!(parse(&status), expected, "input: {status}");
        }

        let empty_boxes = parse(&json!({
            "box_extras": {
                "auto_refill": [1],
                "boxes": []
            }
        }));
        assert!(empty_boxes.available);
        assert_eq!(empty_boxes.auto_refill, Some(vec![1]));
        assert!(empty_boxes.boxes.is_empty());

        let offline_only = parse(&json!({
            "box_extras": {
                "boxes": [{"is_online": 0}, {"is_online": 0}]
            }
        }));
        assert!(offline_only.available);
        assert!(offline_only.boxes.is_empty());
    }

    #[test]
    fn privacy_drops_strings_metadata_and_unobserved_fields() {
        let status = parse(&json!({
            "box485": {"box_count": 4},
            "save_variables": {"variables": {"filament_slot0": "SECRET-FILAMENT"}},
            "box_extras": {
                "loaded_slot": "slot-secret-token",
                "auto_refill": ["SECRET-SLOT"],
                "last_load_slot": "slot0",
                "is_tool_change": "SECRET-CHANGE",
                "boxes": [{
                    "is_online": 1,
                    "aht20_temp": "SECRET-TEMPERATURE",
                    "aht20_humidity": "31",
                    "box_target_temp": "SECRET-TARGET",
                    "dry_state": "SECRET-DRY",
                    "serial_number": "SECRET-SERIAL",
                    "filament_info": [{
                        "filament_str": "SECRET PLA",
                        "vendor_str": "SECRET-VENDOR",
                        "color_rgb_str": ["#FAFAFA"]
                    }],
                    "box_inserted_0": "SECRET-FLAG",
                    "filament_inserted_0": 1,
                    "slots": [
                        {
                            "index": 0,
                            "info_from_rfid": "SECRET-RFID-FLAG",
                            "read_rfid_state": "SECRET-RFID-STATE",
                            "uid": "SECRET-UID",
                            "tag_data": [1, 2, 3]
                        },
                        {"index": "SECRET-INDEX"}
                    ]
                }]
            }
        }));

        assert!(status.available);
        assert_eq!(status.loaded_slot, None);
        assert_eq!(status.auto_refill, None);
        assert_eq!(status.boxes.len(), 1);
        let box_info = &status.boxes[0];
        assert_eq!(box_info.temperature, None);
        assert_eq!(box_info.humidity, None);
        assert_eq!(box_info.target, None);
        assert_eq!(box_info.dry_state, None);
        assert_eq!(
            box_info.slots,
            vec![Slot {
                index: 0,
                inserted: None,
                filament_inserted: Some(true),
                rfid_state: None,
                from_rfid: None,
            }]
        );

        let serialized = serde_json::to_string(&status).expect("serialize box status");
        for forbidden in [
            "SECRET",
            "secret",
            "SECRET-UID",
            "filament_info",
            "last_load_slot",
            "serial_number",
            "box485",
            "box_count",
            "save_variables",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "serialized output leaked {forbidden}: {serialized}"
            );
        }
    }

    #[test]
    fn sentinel_values_are_null_and_codes_are_not_interpreted() {
        let status = parse(&json!({
            "box_extras": {
                "loaded_slot": "slot16",
                "auto_refill": [0, 15],
                "boxes": [{
                    "is_online": 2,
                    "aht20_temp": null,
                    "aht20_humidity": "31",
                    "box_target_temp": true,
                    "dry_state": 7,
                    "box_inserted_0": 2,
                    "filament_inserted_0": -1,
                    "box_inserted_1": true,
                    "filament_inserted_1": false,
                    "slots": [
                        {"index": 0, "info_from_rfid": 2, "read_rfid_state": 99},
                        {"index": 1, "info_from_rfid": 1, "read_rfid_state": -1},
                        {"index": 16, "info_from_rfid": 0, "read_rfid_state": 0},
                        {"index": "0"},
                        null
                    ]
                }]
            }
        }));

        assert!(status.available);
        assert_eq!(status.loaded_slot, None);
        assert_eq!(status.auto_refill, Some(vec![0, 15]));
        assert_eq!(status.boxes.len(), 1);
        assert_eq!(status.boxes[0].online, None);
        assert_eq!(status.boxes[0].temperature, None);
        assert_eq!(status.boxes[0].humidity, None);
        assert_eq!(status.boxes[0].target, None);
        assert_eq!(status.boxes[0].dry_state, Some(7));
        assert_eq!(
            status.boxes[0].slots,
            vec![
                Slot {
                    index: 0,
                    inserted: None,
                    filament_inserted: None,
                    rfid_state: Some(99),
                    from_rfid: None,
                },
                Slot {
                    index: 1,
                    inserted: Some(true),
                    filament_inserted: Some(false),
                    rfid_state: Some(-1),
                    from_rfid: Some(true),
                },
            ]
        );

        for loaded_slot in [
            json!("slot-1"),
            json!("slot256"),
            json!("slot"),
            json!("slot1x"),
            json!("SLOT1"),
            json!(15),
            json!(null),
        ] {
            let parsed = parse(&json!({"box_extras": {"loaded_slot": loaded_slot}}));
            assert_eq!(parsed.loaded_slot, None, "loaded_slot: {loaded_slot}");
        }
        for loaded_slot in ["slot0", "slot15"] {
            let parsed = parse(&json!({"box_extras": {"loaded_slot": loaded_slot}}));
            assert_eq!(
                parsed.loaded_slot,
                Some(loaded_slot.trim_start_matches("slot").parse().unwrap()),
                "loaded_slot: {loaded_slot}"
            );
        }

        for auto_refill in [
            json!([0, 16]),
            json!([-1]),
            json!(["2"]),
            json!([1.0]),
            json!([null]),
            json!("[]"),
            json!(0),
        ] {
            let parsed = parse(&json!({"box_extras": {"auto_refill": auto_refill}}));
            assert_eq!(parsed.auto_refill, None, "auto_refill: {auto_refill}");
        }
        let empty = parse(&json!({"box_extras": {"auto_refill": []}}));
        assert_eq!(empty.auto_refill, Some(Vec::new()));
    }
}
