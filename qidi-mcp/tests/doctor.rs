mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use qidi_mcp::doctor::{DoctorReport, DoctorSection, DoctorSections, DoctorStatus, diagnose};
use serde_json::{Value, json};
use support::{TempConfig, TempDir};

fn ok_report() -> DoctorReport {
    DoctorReport::new(DoctorSection::ok(), DoctorSection::ok())
}

fn printer_error_report() -> DoctorReport {
    DoctorReport::new(
        DoctorSection::error(
            "invalid_printer_config",
            "printer.base_url must use http or https",
        ),
        DoctorSection::ok(),
    )
}

fn object_keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn ok_report_round_trips_with_exact_fields() {
    let report = ok_report();

    let value = serde_json::to_value(&report).expect("serialize ok report");
    assert_eq!(
        value,
        json!({
            "status": "ok",
            "sections": {
                "printer": {
                    "status": "ok",
                    "error_kind": null,
                    "message": null
                },
                "profiles": {
                    "status": "ok",
                    "error_kind": null,
                    "message": null
                }
            }
        })
    );
    assert_eq!(object_keys(&value), ["sections", "status"]);

    let sections = value["sections"].as_object().expect("sections object");
    assert_eq!(sections.len(), 2);
    assert_eq!(
        object_keys(&sections["printer"]),
        ["error_kind", "message", "status"]
    );
    assert_eq!(
        object_keys(&sections["profiles"]),
        ["error_kind", "message", "status"]
    );

    let decoded: DoctorReport = serde_json::from_value(value).expect("deserialize ok report");
    assert_eq!(decoded, report);
    assert_eq!(decoded.status, DoctorStatus::Ok);
    assert!(decoded.is_ok());
}

#[test]
fn error_report_round_trips_with_exact_fields() {
    let report = printer_error_report();

    let value = serde_json::to_value(&report).expect("serialize error report");
    assert_eq!(
        value,
        json!({
            "status": "error",
            "sections": {
                "printer": {
                    "status": "error",
                    "error_kind": "invalid_printer_config",
                    "message": "printer.base_url must use http or https"
                },
                "profiles": {
                    "status": "ok",
                    "error_kind": null,
                    "message": null
                }
            }
        })
    );
    assert_eq!(object_keys(&value), ["sections", "status"]);

    let sections = value["sections"].as_object().expect("sections object");
    assert_eq!(sections.len(), 2);
    assert_eq!(
        object_keys(&sections["printer"]),
        ["error_kind", "message", "status"]
    );
    assert_eq!(
        object_keys(&sections["profiles"]),
        ["error_kind", "message", "status"]
    );

    let decoded: DoctorReport = serde_json::from_value(value).expect("deserialize error report");
    assert_eq!(decoded, report);
    assert_eq!(decoded.status, DoctorStatus::Error);
    assert!(!decoded.is_ok());
}

#[test]
fn ok_section_error_fields_are_null() {
    let section = DoctorSection::ok();
    let value = serde_json::to_value(&section).expect("serialize ok section");

    assert_eq!(value["status"], json!("ok"));
    assert_eq!(value["error_kind"], Value::Null);
    assert_eq!(value["message"], Value::Null);
    assert_eq!(section.error_kind, None);
    assert_eq!(section.message, None);
}

#[test]
fn error_section_error_fields_are_present_strings() {
    let section = DoctorSection::error("config_read", "could not read configuration file");
    let value = serde_json::to_value(&section).expect("serialize error section");

    assert_eq!(value["status"], json!("error"));
    assert_eq!(value["error_kind"], json!("config_read"));
    assert_eq!(value["message"], json!("could not read configuration file"));

    let decoded: DoctorSection = serde_json::from_value(value).expect("deserialize error section");
    assert_eq!(decoded, section);
}

#[test]
fn overall_status_is_error_when_either_section_is_error() {
    let cases = [
        (DoctorSection::ok(), DoctorSection::ok(), DoctorStatus::Ok),
        (
            DoctorSection::error("config_read", "could not read configuration file"),
            DoctorSection::ok(),
            DoctorStatus::Error,
        ),
        (
            DoctorSection::ok(),
            DoctorSection::error(
                "invalid_profile_config",
                "profiles configuration has invalid or unknown fields",
            ),
            DoctorStatus::Error,
        ),
        (
            DoctorSection::error("config_read", "could not read configuration file"),
            DoctorSection::error("config_read", "could not read configuration file"),
            DoctorStatus::Error,
        ),
    ];

    for (printer, profiles, expected) in cases {
        let report = DoctorReport::new(printer, profiles);
        assert_eq!(report.status, expected);
        assert_eq!(report.is_ok(), expected == DoctorStatus::Ok);
        let decoded: DoctorReport =
            serde_json::from_value(serde_json::to_value(&report).expect("serialize report"))
                .expect("deserialize report");
        assert_eq!(decoded, report);
    }
}

#[test]
fn sections_contract_has_only_printer_then_profiles() {
    let sections = DoctorSections {
        printer: DoctorSection::ok(),
        profiles: DoctorSection::error(
            "invalid_profile_config",
            "profiles.qidi_studio_roots entries must be non-empty absolute paths",
        ),
    };
    let value = serde_json::to_value(&sections).expect("serialize sections");

    assert_eq!(object_keys(&value), ["printer", "profiles"]);
    let encoded = serde_json::to_string(&sections).expect("serialize sections to text");
    let printer_pos = encoded.find("\"printer\"").expect("printer field");
    let profiles_pos = encoded.find("\"profiles\"").expect("profiles field");
    assert!(printer_pos < profiles_pos);
}

#[test]
fn serialized_field_order_is_deterministic() {
    let report = printer_error_report();

    let compact = serde_json::to_string(&report).expect("serialize compact");
    let expected_compact = concat!(
        r#"{"status":"error","sections":{"printer":{"status":"error","#,
        r#""error_kind":"invalid_printer_config","#,
        r#""message":"printer.base_url must use http or https"},"#,
        r#""profiles":{"status":"ok","error_kind":null,"message":null}}}"#
    );
    assert_eq!(compact, expected_compact);

    let pretty = serde_json::to_string_pretty(&report).expect("serialize pretty");
    let expected_pretty = r#"{
  "status": "error",
  "sections": {
    "printer": {
      "status": "error",
      "error_kind": "invalid_printer_config",
      "message": "printer.base_url must use http or https"
    },
    "profiles": {
      "status": "ok",
      "error_kind": null,
      "message": null
    }
  }
}"#;
    assert_eq!(pretty, expected_pretty);
    assert_eq!(
        serde_json::to_string(&report).expect("serialize compact again"),
        compact
    );
}

#[test]
fn report_rejects_unknown_fields() {
    let value = json!({
        "status": "ok",
        "sections": {
            "printer": { "status": "ok", "error_kind": null, "message": null },
            "profiles": { "status": "ok", "error_kind": null, "message": null }
        },
        "path": "/tmp/synthetic"
    });
    assert!(serde_json::from_value::<DoctorReport>(value).is_err());

    let nested = json!({
        "status": "ok",
        "sections": {
            "printer": { "status": "ok", "error_kind": null, "message": null, "base_url": "http://127.0.0.1" },
            "profiles": { "status": "ok", "error_kind": null, "message": null }
        }
    });
    assert!(serde_json::from_value::<DoctorReport>(nested).is_err());
}

fn collect_snapshot(root: &Path, dir: &Path, snapshot: &mut BTreeMap<PathBuf, Vec<u8>>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read snapshot directory")
        .map(|entry| entry.expect("snapshot directory entry").path())
        .collect();
    entries.sort();
    for entry in entries {
        if entry.is_dir() {
            collect_snapshot(root, &entry, snapshot);
        } else {
            let relative = entry
                .strip_prefix(root)
                .expect("snapshot entry is inside root")
                .to_path_buf();
            let bytes = fs::read(&entry).expect("read snapshot file");
            snapshot.insert(relative, bytes);
        }
    }
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut snapshot = BTreeMap::new();
    collect_snapshot(root, root, &mut snapshot);
    snapshot
}

fn diagnose_checked(config_path: &Path, root: &Path) -> DoctorReport {
    let before = snapshot_tree(root);
    let report = diagnose(config_path);
    let after = snapshot_tree(root);
    assert_eq!(before, after, "configuration snapshot must be unchanged");
    report
}

fn config_root(config: &TempConfig) -> &Path {
    config.path().parent().expect("temporary config directory")
}

#[test]
fn valid_sections_both_report_ok() {
    let config = TempConfig::new(
        r#"
[printer]
base_url = "http://printer.local:7125"
api_key = "synthetic-token"

[profiles]
qidi_studio_roots = ["/synthetic/qidi-studio"]
orca_slicer_roots = ["/synthetic/orca-slicer"]
"#,
    );

    let report = diagnose_checked(config.path(), config_root(&config));
    assert_eq!(
        report,
        DoctorReport::new(DoctorSection::ok(), DoctorSection::ok())
    );
    assert_eq!(report.status, DoctorStatus::Ok);
    assert!(report.sections.printer.error_kind.is_none());
    assert!(report.sections.profiles.error_kind.is_none());
}

#[test]
fn missing_printer_keeps_profiles_ok() {
    let config = TempConfig::new(
        r#"
[profiles]
qidi_studio_roots = ["/synthetic/qidi-studio"]
"#,
    );

    let report = diagnose_checked(config.path(), config_root(&config));
    assert_eq!(report.status, DoctorStatus::Error);
    assert_eq!(
        report.sections.printer,
        DoctorSection::error("invalid_printer_config", "missing [printer] section")
    );
    assert_eq!(report.sections.profiles, DoctorSection::ok());
}

#[test]
fn invalid_printer_keeps_profiles_ok() {
    let config = TempConfig::new(
        r#"
[printer]
base_url = "ftp://printer.local"

[profiles]
orca_slicer_roots = ["/synthetic/orca-slicer"]
"#,
    );

    let report = diagnose_checked(config.path(), config_root(&config));
    assert_eq!(report.status, DoctorStatus::Error);
    assert_eq!(
        report.sections.printer,
        DoctorSection::error(
            "invalid_printer_config",
            "printer.base_url must use http or https"
        )
    );
    assert_eq!(report.sections.profiles, DoctorSection::ok());
}

#[test]
fn invalid_profiles_keeps_printer_ok() {
    let config = TempConfig::new(
        r#"
[printer]
base_url = "http://printer.local:7125"

[profiles]
qidi_studio_roots = ["relative/path"]
"#,
    );

    let report = diagnose_checked(config.path(), config_root(&config));
    assert_eq!(report.status, DoctorStatus::Error);
    assert_eq!(report.sections.printer, DoctorSection::ok());
    assert_eq!(
        report.sections.profiles,
        DoctorSection::error(
            "invalid_profile_config",
            "profiles.qidi_studio_roots entries must be non-empty absolute paths"
        )
    );
}

#[test]
fn absent_profiles_section_reports_ok() {
    let config = TempConfig::new(
        r#"
[printer]
base_url = "http://printer.local:7125"
"#,
    );

    let report = diagnose_checked(config.path(), config_root(&config));
    assert_eq!(report.status, DoctorStatus::Ok);
    assert_eq!(report.sections.printer, DoctorSection::ok());
    assert_eq!(report.sections.profiles, DoctorSection::ok());
}

#[test]
fn nonexistent_absolute_profile_roots_report_ok_without_root_checks() {
    let temp = TempDir::new("doctor", "nonexistent-roots");
    let qidi_root = temp.path().join("missing-qidi-root");
    let orca_root = temp.path().join("missing-orca-root");
    assert!(!qidi_root.exists());
    assert!(!orca_root.exists());
    assert!(qidi_root.is_absolute());
    assert!(orca_root.is_absolute());

    let contents = format!(
        "[printer]\nbase_url = \"http://printer.local:7125\"\n\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        qidi_root.display(),
        orca_root.display()
    );
    let config_path = temp.path().join("config.toml");
    fs::write(&config_path, contents).expect("write synthetic configuration");

    let report = diagnose_checked(&config_path, temp.path());
    assert_eq!(report.status, DoctorStatus::Ok);
    assert_eq!(report.sections.printer, DoctorSection::ok());
    assert_eq!(report.sections.profiles, DoctorSection::ok());
    assert!(!qidi_root.exists());
    assert!(!orca_root.exists());
}

#[test]
fn missing_file_reports_config_read_for_both_sections() {
    let temp = TempDir::new("doctor", "missing-file");
    let config_path = temp.path().join("missing.toml");
    assert!(!config_path.exists());

    let report = diagnose_checked(&config_path, temp.path());
    assert_eq!(report.status, DoctorStatus::Error);
    let expected = DoctorSection::error("config_read", "could not read configuration file");
    assert_eq!(report.sections.printer, expected);
    assert_eq!(report.sections.profiles, expected);
}

#[test]
fn unreadable_file_reports_config_read_for_both_sections() {
    let temp = TempDir::new("doctor", "unreadable-file");
    let config_path = temp.path().join("unreadable.toml");
    fs::create_dir(&config_path).expect("create directory at configuration path");

    let report = diagnose_checked(&config_path, temp.path());
    assert_eq!(report.status, DoctorStatus::Error);
    let expected = DoctorSection::error("config_read", "could not read configuration file");
    assert_eq!(report.sections.printer, expected);
    assert_eq!(report.sections.profiles, expected);
}

#[test]
fn malformed_toml_reports_config_read_for_both_sections() {
    let config = TempConfig::new(
        r#"
[printer]
api_key = "unterminated-sentinel
"#,
    );

    let report = diagnose_checked(config.path(), config_root(&config));
    assert_eq!(report.status, DoctorStatus::Error);
    let expected = DoctorSection::error("config_read", "configuration file is not valid TOML");
    assert_eq!(report.sections.printer, expected);
    assert_eq!(report.sections.profiles, expected);
}

#[test]
fn relative_profile_root_does_not_echo_the_path() {
    let sentinel = "relative/secret-profile-root-sentinel";
    let config = TempConfig::new(&format!(
        "[printer]\nbase_url = \"http://printer.local:7125\"\n\n[profiles]\nqidi_studio_roots = [\"{sentinel}\"]\n"
    ));

    let report = diagnose_checked(config.path(), config_root(&config));
    assert_eq!(report.sections.printer, DoctorSection::ok());
    let profiles = &report.sections.profiles;
    assert_eq!(
        profiles.error_kind.as_deref(),
        Some("invalid_profile_config")
    );
    assert_eq!(
        profiles.message.as_deref(),
        Some("profiles.qidi_studio_roots entries must be non-empty absolute paths")
    );
    let encoded = serde_json::to_string(&report).expect("serialize report");
    assert!(!encoded.contains(sentinel));
    assert!(!encoded.contains("secret-profile-root-sentinel"));
}

#[test]
fn configuration_file_snapshot_is_unchanged_after_success_and_failure() {
    let valid = TempConfig::new(
        r#"
[printer]
base_url = "http://printer.local:7125"

[profiles]
qidi_studio_roots = ["/synthetic/qidi-studio"]
"#,
    );
    let valid_root = config_root(&valid);
    let valid_before = snapshot_tree(valid_root);
    let valid_report = diagnose(valid.path());
    assert_eq!(valid_report.status, DoctorStatus::Ok);
    assert_eq!(snapshot_tree(valid_root), valid_before);

    let invalid = TempConfig::new(
        r#"
[printer]
base_url = "ftp://printer.local"
"#,
    );
    let invalid_root = config_root(&invalid);
    let invalid_before = snapshot_tree(invalid_root);
    let invalid_report = diagnose(invalid.path());
    assert_eq!(invalid_report.status, DoctorStatus::Error);
    assert_eq!(snapshot_tree(invalid_root), invalid_before);
}
