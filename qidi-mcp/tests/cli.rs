use std::process::Command;

fn qidic() -> Command {
    Command::new(env!("CARGO_BIN_EXE_qidic"))
}

#[test]
fn help_output_lists_qidic_usage() {
    let output = qidic().arg("--help").output().expect("run qidic --help");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 help output");
    assert!(stdout.contains("Usage: qidic"));
    assert!(stdout.contains("Read-only QIDI printer status and local profile inspection"));
}

#[test]
fn version_output_matches_package_version() {
    let output = qidic()
        .arg("--version")
        .output()
        .expect("run qidic --version");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 version output");
    assert_eq!(
        stdout.trim(),
        format!("qidic {}", env!("CARGO_PKG_VERSION"))
    );
}

mod support;

use std::net::TcpListener;

use qidi_mcp::model::{PrinterStatus, Readiness};
use serde_json::json;
use support::{KlipperState, MockServer, TempConfig};

fn printer_config(base_url: &str, timeout_ms: u64) -> TempConfig {
    TempConfig::new(&format!(
        "[printer]\nbase_url = \"{base_url}\"\ntimeout_ms = {timeout_ms}\n"
    ))
}

#[test]
fn status_text_succeeds_without_a_slicer() {
    let server = MockServer::start(KlipperState::Ready);
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 status output");
    assert!(stdout.contains("Readiness: ready"));
    assert!(stdout.contains("Progress: 0%"));
    assert!(stdout.contains("Nozzle temperature: 210 C"));
    assert!(stdout.contains("Bed temperature: 60 C"));
    assert!(stdout.contains("Chamber temperature: unavailable"));
    server.assert_read_only();
}

#[test]
fn status_json_matches_the_typed_status() {
    let server = MockServer::start(KlipperState::Ready);
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["status", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status --json");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 status output");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("status JSON");
    let expected = json!({
        "readiness": "ready",
        "progress": 0.0,
        "nozzle_temperature": 210.0,
        "bed_temperature": 60.0,
        "chamber_temperature": null
    });
    assert_eq!(value, expected);

    let decoded: PrinterStatus = serde_json::from_value(value).expect("decode status");
    assert_eq!(decoded.readiness, Readiness::Ready);
    assert_eq!(decoded.progress, Some(0.0));
    assert_eq!(decoded.chamber_temperature, None);
    server.assert_read_only();
}

#[test]
fn status_format_json_option_matches_json_flag() {
    let server = MockServer::start(KlipperState::Starting);
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["status", "--format", "json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status --format json");

    assert!(output.status.success());
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("status JSON output");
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
    server.assert_read_only();
}

#[test]
fn status_connection_failure_exits_nonzero() {
    let listener =
        TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind unused local port");
    let addr = listener.local_addr().expect("unused port address");
    drop(listener);
    let config = printer_config(&format!("http://{addr}"), 500);

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with unreachable printer");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("connection"));
    assert!(stderr.contains("could not connect to printer"));
}

#[test]
fn status_succeeds_when_profiles_section_is_broken() {
    let server = MockServer::start(KlipperState::Ready);
    let config = TempConfig::new(&format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 2000\n\n[profiles]\nqidi_studio_roots = [\"relative/path\"]\nunknown = 1\n",
        server.base_url()
    ));

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with broken profiles section");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 status output");
    assert!(stdout.contains("Readiness: ready"));
    server.assert_read_only();
}

#[test]
fn status_missing_config_exits_nonzero() {
    let config = TempConfig::new("");
    std::fs::remove_file(config.path()).expect("remove temp config");

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with missing config");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("config_read"));
    assert!(stderr.contains("could not read configuration file"));
}

#[test]
fn status_malformed_config_does_not_leak_api_key() {
    let secret = "cli-secret-sentinel";
    let config = TempConfig::new(&format!(
        "[printer]\nbase_url = \"http://printer.local\"\napi_key = \"{secret}\n"
    ));

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with malformed config");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("config_read"));
    assert!(!stderr.contains(secret));
}
