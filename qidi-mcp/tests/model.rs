use std::collections::BTreeMap;

use qidi_mcp::model::{
    ComparisonDiagnostic, ComparisonResult, ComparisonSummary, DifferenceEntry, DifferenceSide,
    DifferenceState, Error, InspectionRequest, InspectionResult, PresetKind, PresetOrigin,
    PresetReference, PresetSummary, PrinterStatus, ProfileSelector, Readiness, Slicer,
};
use serde_json::{Value, json};

fn zero_progress_status() -> PrinterStatus {
    PrinterStatus {
        readiness: Readiness::Ready,
        progress: Some(0.0),
        nozzle_temperature: Some(200.0),
        bed_temperature: Some(60.0),
        chamber_temperature: None,
    }
}

#[test]
fn status_zero_progress_round_trips_as_zero_not_null() {
    let status = zero_progress_status();

    let value = serde_json::to_value(&status).expect("serialize status");
    assert_eq!(value["progress"].as_f64(), Some(0.0));
    assert_eq!(value["chamber_temperature"], serde_json::Value::Null);
    assert!(
        serde_json::to_string(&status)
            .expect("serialize status to text")
            .contains("\"progress\":0.0")
    );

    let decoded: PrinterStatus = serde_json::from_value(value).expect("deserialize status");
    assert_eq!(decoded, status);
}

#[test]
fn status_missing_fields_default_to_unavailable_and_round_trip() {
    let input = json!({ "readiness": "starting" });
    let status: PrinterStatus = serde_json::from_value(input).expect("deserialize minimal status");

    assert_eq!(status.readiness, Readiness::Starting);
    assert_eq!(status.progress, None);
    assert_eq!(status.nozzle_temperature, None);
    assert_eq!(status.bed_temperature, None);
    assert_eq!(status.chamber_temperature, None);

    let value = serde_json::to_value(&status).expect("serialize status");
    assert_eq!(
        value,
        json!({
            "readiness": "starting",
            "progress": null,
            "nozzle_temperature": null,
            "bed_temperature": null,
            "chamber_temperature": null
        })
    );

    let decoded: PrinterStatus = serde_json::from_value(value).expect("deserialize status");
    assert_eq!(decoded, status);
}

#[test]
fn status_explicit_nulls_round_trip() {
    let input = json!({
        "readiness": "disconnected",
        "progress": null,
        "nozzle_temperature": null,
        "bed_temperature": null,
        "chamber_temperature": null
    });
    let status: PrinterStatus = serde_json::from_value(input.clone()).expect("deserialize status");

    assert_eq!(status.readiness, Readiness::Disconnected);
    assert_eq!(status.progress, None);
    assert_eq!(status.chamber_temperature, None);
    assert_eq!(
        serde_json::to_value(&status).expect("serialize status"),
        input
    );
}

#[test]
fn readiness_variants_round_trip() {
    let variants = [
        (Readiness::Ready, "ready"),
        (Readiness::Starting, "starting"),
        (Readiness::Disconnected, "disconnected"),
        (Readiness::Unknown, "unknown"),
    ];

    for (variant, expected) in variants {
        let value = serde_json::to_value(variant).expect("serialize readiness");
        assert_eq!(value, json!(expected));
        let decoded: Readiness = serde_json::from_value(value).expect("deserialize readiness");
        assert_eq!(decoded, variant);
    }
}

#[test]
fn preset_summary_round_trips_and_keeps_slicer_identity() {
    let qidi = PresetSummary {
        slicer: Slicer::QidiStudio,
        kind: PresetKind::Machine,
        origin: PresetOrigin::Bundled,
        id: "qidi/Q2".to_string(),
        name: "QIDI Q2".to_string(),
    };
    let orca = PresetSummary {
        slicer: Slicer::OrcaSlicer,
        kind: PresetKind::Machine,
        origin: PresetOrigin::Bundled,
        id: "qidi/Q2".to_string(),
        name: "QIDI Q2".to_string(),
    };

    let value = serde_json::to_value(&qidi).expect("serialize preset");
    assert_eq!(value["slicer"], json!("qidi_studio"));
    assert_eq!(value["kind"], json!("machine"));
    assert_eq!(value["origin"], json!("bundled"));

    let decoded: PresetSummary = serde_json::from_value(value).expect("deserialize preset");
    assert_eq!(decoded, qidi);
    assert_ne!(qidi, orca);

    let orca_value = serde_json::to_value(&orca).expect("serialize preset");
    assert_eq!(orca_value["slicer"], json!("orca_slicer"));
    let orca_decoded: PresetSummary =
        serde_json::from_value(orca_value).expect("deserialize preset");
    assert_eq!(orca_decoded, orca);
}

fn preset_reference(slicer: Slicer, name: &str, version: Option<&str>) -> PresetReference {
    PresetReference {
        slicer,
        kind: PresetKind::Process,
        origin: PresetOrigin::User,
        id: "process/local".to_string(),
        name: name.to_string(),
        slicer_version: version.map(str::to_string),
    }
}

fn difference_side(state: DifferenceState, value: Value) -> DifferenceSide {
    DifferenceSide { state, value }
}

#[test]
fn profile_selector_round_trips_with_missing_and_explicit_origin() {
    let without_origin = ProfileSelector {
        slicer: Slicer::QidiStudio,
        kind: PresetKind::Machine,
        origin: None,
        id: "qidi/Q2".to_string(),
    };
    let value = serde_json::to_value(&without_origin).expect("serialize selector");
    assert_eq!(
        value,
        json!({
            "slicer": "qidi_studio",
            "kind": "machine",
            "origin": null,
            "id": "qidi/Q2"
        })
    );
    let decoded: ProfileSelector = serde_json::from_value(value).expect("deserialize selector");
    assert_eq!(decoded, without_origin);

    let missing_origin: ProfileSelector = serde_json::from_value(json!({
        "slicer": "qidi_studio",
        "kind": "machine",
        "id": "qidi/Q2"
    }))
    .expect("deserialize selector without origin field");
    assert_eq!(missing_origin, without_origin);

    let with_origin = ProfileSelector {
        origin: Some(PresetOrigin::Bundled),
        ..without_origin
    };
    let value = serde_json::to_value(&with_origin).expect("serialize selector");
    assert_eq!(value["origin"], json!("bundled"));
    let decoded: ProfileSelector = serde_json::from_value(value).expect("deserialize selector");
    assert_eq!(decoded, with_origin);
}

#[test]
fn preset_reference_round_trips_with_missing_and_null_slicer_version() {
    let reference = preset_reference(Slicer::OrcaSlicer, "Local Process", None);
    let value = serde_json::to_value(&reference).expect("serialize reference");
    assert_eq!(
        value,
        json!({
            "slicer": "orca_slicer",
            "kind": "process",
            "origin": "user",
            "id": "process/local",
            "name": "Local Process",
            "slicer_version": null
        })
    );
    let decoded: PresetReference = serde_json::from_value(value).expect("deserialize reference");
    assert_eq!(decoded, reference);

    let missing_version: PresetReference = serde_json::from_value(json!({
        "slicer": "orca_slicer",
        "kind": "process",
        "origin": "user",
        "id": "process/local",
        "name": "Local Process"
    }))
    .expect("deserialize reference without slicer_version");
    assert_eq!(missing_version, reference);

    let with_version = preset_reference(Slicer::QidiStudio, "Other Process", Some("2.1.0"));
    let value = serde_json::to_value(&with_version).expect("serialize reference");
    assert_eq!(value["slicer_version"], json!("2.1.0"));
    let decoded: PresetReference = serde_json::from_value(value).expect("deserialize reference");
    assert_eq!(decoded, with_version);
}

#[test]
fn difference_sides_round_trip_missing_null_and_empty_states() {
    let cases = [
        (
            difference_side(DifferenceState::Missing, Value::Null),
            "missing",
            Value::Null,
        ),
        (
            difference_side(DifferenceState::Null, Value::Null),
            "null",
            Value::Null,
        ),
        (
            difference_side(DifferenceState::EmptyString, Value::Null),
            "empty_string",
            Value::Null,
        ),
        (
            difference_side(DifferenceState::EmptyArray, Value::Null),
            "empty_array",
            Value::Null,
        ),
        (
            difference_side(DifferenceState::Value, json!("")),
            "value",
            json!(""),
        ),
    ];

    for (side, state, expected_value) in cases {
        let value = serde_json::to_value(&side).expect("serialize difference side");
        assert_eq!(
            value,
            json!({
                "state": state,
                "value": expected_value
            })
        );
        let decoded: DifferenceSide =
            serde_json::from_value(value).expect("deserialize difference side");
        assert_eq!(decoded, side);
    }
}

#[test]
fn comparison_result_round_trips_and_keeps_only_documented_fields() {
    let result = ComparisonResult {
        left: preset_reference(Slicer::QidiStudio, "Left Process", None),
        right: preset_reference(Slicer::OrcaSlicer, "Right Process", Some("2.1.0")),
        differences: vec![
            DifferenceEntry {
                path: vec!["layers".to_string(), "height".to_string()],
                left: difference_side(DifferenceState::Value, json!(0.2)),
                right: difference_side(DifferenceState::Value, json!(0.25)),
            },
            DifferenceEntry {
                path: vec!["missing_key".to_string()],
                left: difference_side(DifferenceState::Missing, Value::Null),
                right: difference_side(DifferenceState::Null, Value::Null),
            },
            DifferenceEntry {
                path: vec!["empty_text".to_string()],
                left: difference_side(DifferenceState::EmptyString, Value::Null),
                right: difference_side(DifferenceState::Value, json!("")),
            },
            DifferenceEntry {
                path: vec!["empty_list".to_string()],
                left: difference_side(DifferenceState::EmptyArray, Value::Null),
                right: difference_side(DifferenceState::Value, json!([])),
            },
        ],
        summary: ComparisonSummary {
            difference_count: 4,
        },
        diagnostics: vec![ComparisonDiagnostic {
            slicer: Slicer::QidiStudio,
            origin: PresetOrigin::Bundled,
            kind: PresetKind::Machine,
            id: "qidi/Q2".to_string(),
            message: "preset has a cyclic inheritance chain".to_string(),
        }],
    };

    let value = serde_json::to_value(&result).expect("serialize comparison result");
    let top_keys: Vec<&str> = value
        .as_object()
        .expect("result is an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        top_keys,
        ["diagnostics", "differences", "left", "right", "summary"]
    );
    for reference in [&value["left"], &value["right"]] {
        let keys: Vec<&str> = reference
            .as_object()
            .expect("reference is an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["id", "kind", "name", "origin", "slicer", "slicer_version"]
        );
    }
    for difference in value["differences"]
        .as_array()
        .expect("differences is an array")
    {
        let keys: Vec<&str> = difference
            .as_object()
            .expect("difference is an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["left", "path", "right"]);
        for side_key in ["left", "right"] {
            let side_keys: Vec<&str> = difference[side_key]
                .as_object()
                .expect("difference side is an object")
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(side_keys, ["state", "value"]);
        }
    }
    let summary_keys: Vec<&str> = value["summary"]
        .as_object()
        .expect("summary is an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(summary_keys, ["difference_count"]);
    let diagnostic_keys: Vec<&str> = value["diagnostics"][0]
        .as_object()
        .expect("diagnostic is an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        diagnostic_keys,
        ["id", "kind", "message", "origin", "slicer"]
    );

    let decoded: ComparisonResult =
        serde_json::from_value(value.clone()).expect("deserialize comparison result");
    assert_eq!(decoded, result);

    let text = serde_json::to_string(&result).expect("serialize comparison result to text");
    let decoded: ComparisonResult =
        serde_json::from_str(&text).expect("deserialize comparison result from text");
    assert_eq!(decoded, result);
}

#[test]
fn empty_comparison_result_round_trips() {
    let result = ComparisonResult {
        left: preset_reference(Slicer::QidiStudio, "Left Process", None),
        right: preset_reference(Slicer::OrcaSlicer, "Right Process", None),
        differences: Vec::new(),
        summary: ComparisonSummary {
            difference_count: 0,
        },
        diagnostics: Vec::new(),
    };

    let value = serde_json::to_value(&result).expect("serialize empty comparison result");
    assert_eq!(value["differences"], json!([]));
    assert_eq!(value["diagnostics"], json!([]));
    assert_eq!(value["summary"], json!({ "difference_count": 0 }));

    let decoded: ComparisonResult =
        serde_json::from_value(value).expect("deserialize empty comparison result");
    assert_eq!(decoded, result);
}

#[test]
fn errors_round_trip_with_typed_kinds() {
    let errors = [
        (
            Error::InvalidPrinterConfig {
                message: "bad printer".to_string(),
            },
            "invalid_printer_config",
        ),
        (
            Error::InvalidProfileConfig {
                message: "bad profiles".to_string(),
            },
            "invalid_profile_config",
        ),
        (
            Error::ConfigRead {
                message: "unreadable".to_string(),
            },
            "config_read",
        ),
        (
            Error::Connection {
                message: "offline".to_string(),
            },
            "connection",
        ),
        (
            Error::Authentication {
                message: "rejected".to_string(),
            },
            "authentication",
        ),
        (
            Error::Timeout {
                message: "too slow".to_string(),
            },
            "timeout",
        ),
        (
            Error::InvalidResponse {
                message: "malformed".to_string(),
            },
            "invalid_response",
        ),
        (
            Error::Preset {
                message: "broken parent".to_string(),
            },
            "preset",
        ),
        (
            Error::Internal {
                message: "serialization failed".to_string(),
            },
            "internal",
        ),
    ];

    for (error, kind) in errors {
        let value = serde_json::to_value(&error).expect("serialize error");
        assert_eq!(value["kind"], json!(kind));
        assert_eq!(error.kind(), kind);
        assert_eq!(value["message"], json!(error.message()));

        let decoded: Error = serde_json::from_value(value).expect("deserialize error");
        assert_eq!(decoded, error);
        assert_eq!(decoded.to_string(), error.message());
    }
}

fn object_keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .expect("value is an object")
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn inspection_request_round_trips_and_rejects_unknown_fields() {
    let request = InspectionRequest {
        selector: ProfileSelector {
            slicer: Slicer::QidiStudio,
            kind: PresetKind::Process,
            origin: None,
            id: "process/local".to_string(),
        },
    };

    let value = serde_json::to_value(&request).expect("serialize inspection request");
    assert_eq!(object_keys(&value), ["selector"]);
    assert_eq!(
        object_keys(&value["selector"]),
        ["id", "kind", "origin", "slicer"]
    );
    assert_eq!(
        value["selector"],
        json!({
            "slicer": "qidi_studio",
            "kind": "process",
            "origin": null,
            "id": "process/local"
        })
    );

    let decoded: InspectionRequest =
        serde_json::from_value(value.clone()).expect("deserialize inspection request");
    assert_eq!(decoded, request);

    let text = serde_json::to_string(&request).expect("serialize inspection request to text");
    let decoded: InspectionRequest =
        serde_json::from_str(&text).expect("deserialize inspection request from text");
    assert_eq!(decoded, request);

    let with_origin = InspectionRequest {
        selector: ProfileSelector {
            origin: Some(PresetOrigin::Bundled),
            ..request.selector.clone()
        },
    };
    let value = serde_json::to_value(&with_origin).expect("serialize inspection request");
    assert_eq!(value["selector"]["origin"], json!("bundled"));
    let decoded: InspectionRequest =
        serde_json::from_value(value).expect("deserialize inspection request");
    assert_eq!(decoded, with_origin);
}

#[test]
fn inspection_request_rejects_unknown_top_level_and_nested_fields() {
    let selector = json!({
        "slicer": "orca_slicer",
        "kind": "machine",
        "id": "machine/local"
    });

    let unknown_top_level = json!({
        "selector": selector,
        "roots": ["/synthetic/unused"],
        "url": "http://synthetic.invalid"
    });
    assert!(serde_json::from_value::<InspectionRequest>(unknown_top_level).is_err());

    let unknown_nested = json!({
        "selector": {
            "slicer": "orca_slicer",
            "kind": "machine",
            "id": "machine/local",
            "path": "/synthetic/unused"
        }
    });
    assert!(serde_json::from_value::<InspectionRequest>(unknown_nested).is_err());

    let missing_selector = json!({});
    assert!(serde_json::from_value::<InspectionRequest>(missing_selector).is_err());
}

#[test]
fn inspection_result_round_trips_with_fixed_fields_and_null_slicer_version() {
    let reference = preset_reference(Slicer::OrcaSlicer, "Local Process", None);
    let mut parameters = BTreeMap::new();
    parameters.insert("wall_loops".to_string(), json!(3));
    parameters.insert("outer_wall_speed".to_string(), json!(120.0));
    parameters.insert("layer_height".to_string(), json!(0.2));
    parameters.insert("support_enable".to_string(), json!(true));
    parameters.insert("nozzle_diameter".to_string(), json!([0.4, 0.6]));
    let result = InspectionResult {
        preset: reference.clone(),
        parameters,
    };

    let value = serde_json::to_value(&result).expect("serialize inspection result");
    assert_eq!(object_keys(&value), ["parameters", "preset"]);
    assert_eq!(
        object_keys(&value["preset"]),
        ["id", "kind", "name", "origin", "slicer", "slicer_version"]
    );
    assert!(
        value["preset"]
            .as_object()
            .expect("preset is an object")
            .contains_key("slicer_version")
    );
    assert_eq!(value["preset"]["slicer_version"], Value::Null);
    assert_eq!(
        value["preset"],
        serde_json::to_value(&reference).expect("serialize preset reference")
    );
    assert_eq!(
        object_keys(&value["parameters"]),
        [
            "layer_height",
            "nozzle_diameter",
            "outer_wall_speed",
            "support_enable",
            "wall_loops"
        ]
    );

    let text = serde_json::to_string(&result).expect("serialize inspection result to text");
    assert!(text.contains("\"slicer_version\":null"));
    assert!(text.starts_with("{\"preset\":{"));
    let positions: Vec<usize> = [
        "\"layer_height\"",
        "\"nozzle_diameter\"",
        "\"outer_wall_speed\"",
        "\"support_enable\"",
        "\"wall_loops\"",
    ]
    .map(|key| text.find(key).expect("parameter key is serialized"))
    .to_vec();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));

    let decoded: InspectionResult =
        serde_json::from_value(value).expect("deserialize inspection result");
    assert_eq!(decoded, result);

    let decoded: InspectionResult =
        serde_json::from_str(&text).expect("deserialize inspection result from text");
    assert_eq!(decoded, result);
}

#[test]
fn inspection_result_key_order_is_deterministic_and_unknown_version_serializes_null() {
    let mut forward = BTreeMap::new();
    forward.insert("bed_temperature".to_string(), json!(60));
    forward.insert("filament_flow_ratio".to_string(), json!(0.95));
    forward.insert("filament_soluble".to_string(), json!(false));

    let mut reverse = BTreeMap::new();
    reverse.insert("filament_soluble".to_string(), json!(false));
    reverse.insert("filament_flow_ratio".to_string(), json!(0.95));
    reverse.insert("bed_temperature".to_string(), json!(60));

    let reference = PresetReference {
        slicer: Slicer::QidiStudio,
        kind: PresetKind::Filament,
        origin: PresetOrigin::User,
        id: "filament/local".to_string(),
        name: "Local Filament".to_string(),
        slicer_version: None,
    };
    let first = InspectionResult {
        preset: reference.clone(),
        parameters: forward,
    };
    let second = InspectionResult {
        preset: reference,
        parameters: reverse,
    };

    let first_text = serde_json::to_string(&first).expect("serialize first result");
    let second_text = serde_json::to_string(&second).expect("serialize second result");
    assert_eq!(first_text, second_text);
    assert_eq!(
        first_text,
        "{\"preset\":{\"slicer\":\"qidi_studio\",\"kind\":\"filament\",\"origin\":\"user\",\"id\":\"filament/local\",\"name\":\"Local Filament\",\"slicer_version\":null},\"parameters\":{\"bed_temperature\":60,\"filament_flow_ratio\":0.95,\"filament_soluble\":false}}"
    );
    assert_eq!(
        serde_json::from_str::<InspectionResult>(&first_text).expect("deserialize"),
        first
    );
}

#[test]
fn inspection_result_with_empty_parameters_round_trips() {
    let result = InspectionResult {
        preset: preset_reference(Slicer::QidiStudio, "Empty Process", None),
        parameters: BTreeMap::new(),
    };
    let value = serde_json::to_value(&result).expect("serialize empty inspection result");
    assert_eq!(object_keys(&value), ["parameters", "preset"]);
    assert_eq!(value["parameters"], json!({}));
    assert_eq!(value["preset"]["slicer_version"], Value::Null);
    let decoded: InspectionResult =
        serde_json::from_value(value).expect("deserialize empty inspection result");
    assert_eq!(decoded, result);
}
