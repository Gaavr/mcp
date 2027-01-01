//! Synthetic CLI tests for `qidic box`.
//!
//! Every test uses a synthetic scripted server and temporary configuration;
//! no real printer or network listener is contacted.

mod support;

use std::net::TcpListener;
use std::process::Command;

use qidi_mcp::box_status::{BoxInfo, BoxStatus, Slot};
use support::{ScriptedResponse, ScriptedServer, TempConfig};

fn qidic() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_qidic"));
    command.env_remove("QIDIC_CONFIG");
    command
}

fn printer_config(base_url: &str, timeout_ms: u64) -> TempConfig {
    TempConfig::new(&format!(
        "[printer]\nbase_url = \"{base_url}\"\ntimeout_ms = {timeout_ms}\n"
    ))
}

fn route(path: &str) -> &str {
    path.split('?').next().unwrap_or(path)
}

fn server_info() -> String {
    r#"{"result":{"klippy_connected":true,"klippy_state":"ready","warnings":[],"failed_components":[]}}"#
        .to_string()
}

fn main_box_query_response() -> String {
    let box_extras = serde_json::json!({
        "loaded_slot": "slot16",
        "auto_refill": [],
        "raw_metadata": "SECRET-BOX-RAW",
        "boxes": [
            {
                "is_online": 1,
                "aht20_temp": 24.48,
                "aht20_humidity": 31,
                "box_target_temp": 0,
                "dry_state": 0,
                "box_inserted_0": 1,
                "box_inserted_1": 0,
                "box_inserted_2": 0,
                "box_inserted_3": 1,
                "filament_inserted_0": 1,
                "filament_inserted_1": 0,
                "filament_inserted_2": 1,
                "filament_inserted_3": 0,
                "slots": [
                    {"index": 0, "info_from_rfid": 0, "read_rfid_state": 0, "secret": "SECRET-SLOT"},
                    {"index": 1, "info_from_rfid": 0, "read_rfid_state": 0},
                    {"index": 2, "info_from_rfid": 0, "read_rfid_state": 0},
                    {"index": 3, "info_from_rfid": 0, "read_rfid_state": 0}
                ]
            },
            {"is_online": 0, "raw_metadata": "SECRET-OFFLINE"},
            {"is_online": 0},
            {"is_online": 0}
        ]
    });
    serde_json::json!({
        "result": {
            "status": {
                "box_extras": box_extras,
                "box485": {"box_count": 99}
            }
        }
    })
    .to_string()
}

fn main_box_server() -> ScriptedServer {
    ScriptedServer::start(|request| match route(&request.path) {
        "/server/info" => ScriptedResponse::json("200 OK", server_info()),
        "/printer/objects/list" => ScriptedResponse::json(
            "200 OK",
            r#"{"result":{"objects":["print_stats","virtual_sdcard","extruder","heater_bed","box_extras","box485"]}}"#,
        ),
        "/printer/objects/query" => ScriptedResponse::json("200 OK", main_box_query_response()),
        _ => ScriptedResponse::json(
            "404 Not Found",
            r#"{"error":{"code":404,"message":"unknown route"}}"#,
        ),
    })
}

fn expected_main_box_status() -> BoxStatus {
    BoxStatus {
        available: true,
        loaded_slot: None,
        auto_refill: Some(Vec::new()),
        boxes: vec![BoxInfo {
            index: 0,
            online: Some(true),
            temperature: Some(24.48),
            humidity: Some(31.0),
            target: Some(0.0),
            dry_state: Some(0),
            slots: vec![
                Slot {
                    index: 0,
                    inserted: Some(true),
                    filament_inserted: Some(true),
                    rfid_state: Some(0),
                    from_rfid: Some(false),
                },
                Slot {
                    index: 1,
                    inserted: Some(false),
                    filament_inserted: Some(false),
                    rfid_state: Some(0),
                    from_rfid: Some(false),
                },
                Slot {
                    index: 2,
                    inserted: Some(false),
                    filament_inserted: Some(true),
                    rfid_state: Some(0),
                    from_rfid: Some(false),
                },
                Slot {
                    index: 3,
                    inserted: Some(true),
                    filament_inserted: Some(false),
                    rfid_state: Some(0),
                    from_rfid: Some(false),
                },
            ],
        }],
    }
}

#[test]
fn box_help_lists_the_subcommand() {
    let output = qidic()
        .args(["box", "--help"])
        .output()
        .expect("run qidic box --help");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 help output");
    assert!(stdout.contains("--json"));
    assert!(stdout.contains("--format"));
    assert!(stdout.contains("--config"));
}

#[test]
fn box_json_outputs_typed_synthetic_telemetry() {
    let server = main_box_server();
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["box", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic box --json");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 box JSON output");
    let expected = serde_json::to_string_pretty(&expected_main_box_status())
        .expect("serialize expected box status");
    assert_eq!(stdout.trim_end(), expected);
    assert!(!stdout.contains("SECRET"));
    assert!(!stdout.contains("slot16"));
    assert!(!stdout.contains("box485"));
    assert!(!stdout.contains("box_count"));

    let requests = server.requests();
    assert!(requests.len() >= 3);
    assert!(requests.iter().all(|request| request.method == "GET"));
    assert!(
        requests
            .iter()
            .any(|request| route(&request.path) == "/printer/objects/query")
    );
    server.assert_read_only();
}

#[test]
fn box_text_outputs_summary_and_per_slot_data() {
    let server = main_box_server();
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["box", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic box");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 box text output");
    let expected = "\
Available: true
Loaded slot: unavailable
Auto refill: none
Boxes: 1
Box 0: online
  Temperature: 24.48 C
  Humidity: 31 %
  Target: 0 C
  Dry state: 0
  Slot 0: inserted=true filament_inserted=true rfid_state=0 from_rfid=false
  Slot 1: inserted=false filament_inserted=false rfid_state=0 from_rfid=false
  Slot 2: inserted=false filament_inserted=true rfid_state=0 from_rfid=false
  Slot 3: inserted=true filament_inserted=false rfid_state=0 from_rfid=false";
    assert_eq!(stdout.trim_end(), expected);
    assert!(!stdout.contains("SECRET"));
    assert!(!stdout.contains("slot16"));
    server.assert_read_only();
}

#[test]
fn box_format_json_matches_json_flag() {
    let server = main_box_server();
    let config = printer_config(&server.base_url(), 2_000);

    let json_flag = qidic()
        .args(["box", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic box --json");
    let format_flag = qidic()
        .args(["box", "--format", "json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic box --format json");

    assert!(json_flag.status.success());
    assert!(format_flag.status.success());
    assert_eq!(json_flag.stdout, format_flag.stdout);
}

#[test]
fn box_without_discovered_box_extras_returns_defaults_without_telemetry_query() {
    let server = ScriptedServer::start(|request| match route(&request.path) {
        "/server/info" => ScriptedResponse::json("200 OK", server_info()),
        "/printer/objects/list" => ScriptedResponse::json(
            "200 OK",
            r#"{"result":{"objects":["print_stats","virtual_sdcard","extruder","heater_bed","box485"]}}"#,
        ),
        _ => ScriptedResponse::json(
            "404 Not Found",
            r#"{"error":{"code":404,"message":"unknown route"}}"#,
        ),
    });
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["box", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic box --json without box_extras");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 box JSON output");
    let expected =
        serde_json::to_string_pretty(&BoxStatus::default()).expect("serialize default box status");
    assert_eq!(stdout.trim_end(), expected);

    let requests = server.requests();
    assert!(requests.iter().all(|request| request.method == "GET"));
    assert!(
        requests
            .iter()
            .all(|request| route(&request.path) != "/printer/objects/query")
    );
    server.assert_read_only();
}

#[test]
fn box_connection_failure_exits_nonzero() {
    let listener =
        TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind unused local port");
    let addr = listener.local_addr().expect("unused port address");
    drop(listener);
    let config = printer_config(&format!("http://{addr}"), 500);

    let output = qidic()
        .args(["box", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic box with unreachable printer");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("connection"));
    assert!(stderr.contains("could not connect to printer"));
}
