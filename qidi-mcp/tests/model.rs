use qidi_mcp::model::{
    Error, PresetKind, PresetOrigin, PresetSummary, PrinterStatus, Readiness, Slicer,
};
use serde_json::json;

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
