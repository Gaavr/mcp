mod support;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use qidi_mcp::config::{ConfigFile, PrinterConfig};
use qidi_mcp::model::{Error, Readiness};
use qidi_mcp::moonraker::MoonrakerClient;
use support::{KlipperState, MockServer, ScriptedResponse, ScriptedServer};

const SERVER_INFO_JSON: &str = r#"{"result":{"klippy_connected":true,"klippy_state":"ready","warnings":[],"failed_components":[]}}"#;
const OBJECT_LIST_JSON: &str =
    r#"{"result":{"objects":["print_stats","virtual_sdcard","extruder","heater_bed"]}}"#;

struct TempConfig {
    path: PathBuf,
    dir: PathBuf,
}

impl TempConfig {
    fn new(contents: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "qidi-mcp-moonraker-test-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp config dir");
        let path = dir.join("config.toml");
        fs::write(&path, contents).expect("write temp config");
        Self { path, dir }
    }
}

impl Drop for TempConfig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn printer_config(base_url: &str, api_key: Option<&str>, timeout_ms: u64) -> PrinterConfig {
    let api_key_line = api_key
        .map(|key| format!("api_key = \"{key}\"\n"))
        .unwrap_or_default();
    let contents =
        format!("[printer]\nbase_url = \"{base_url}\"\n{api_key_line}timeout_ms = {timeout_ms}\n");
    let temp = TempConfig::new(&contents);
    let config = ConfigFile::new(temp.path.clone());
    config.printer().expect("valid printer config")
}

fn client(base_url: &str, api_key: Option<&str>, timeout_ms: u64) -> MoonrakerClient {
    MoonrakerClient::new(&printer_config(base_url, api_key, timeout_ms))
        .expect("construct Moonraker client")
}

#[test]
fn discover_ready_reports_server_info_and_objects() {
    let server = MockServer::start(KlipperState::Ready);
    let client = client(&server.base_url(), None, 2_000);

    let discovery = client.discover().expect("discover ready printer");
    assert_eq!(discovery.server.readiness, Readiness::Ready);
    assert!(discovery.server.klippy_connected);
    assert!(discovery.server.warnings.is_empty());
    assert!(discovery.server.failed_components.is_empty());
    assert_eq!(
        discovery.objects,
        vec!["print_stats", "virtual_sdcard", "extruder", "heater_bed"]
    );

    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| (request.method.as_str(), request.path.as_str()))
            .collect::<Vec<_>>(),
        vec![("GET", "/server/info"), ("GET", "/printer/objects/list"),]
    );
    server.assert_read_only();
}

#[test]
fn discover_non_ready_skips_object_list() {
    let server = MockServer::start(KlipperState::Starting);
    let client = client(&server.base_url(), None, 2_000);

    let discovery = client.discover().expect("discover starting printer");
    assert_eq!(discovery.server.readiness, Readiness::Starting);
    assert!(!discovery.server.klippy_connected);
    assert!(discovery.objects.is_empty());

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/server/info");
    assert!(requests.iter().all(|request| !request.is_telemetry()));
    server.assert_read_only();
}

#[test]
fn authentication_failure_is_reported_without_leaking_key() {
    let expected_key = "expected-key";
    let rejected_key = "rejected-secret-key-123";
    let server = ScriptedServer::start(move |request| {
        if request.header("x-api-key") == Some(expected_key) {
            ScriptedResponse::json("200 OK", SERVER_INFO_JSON)
        } else {
            ScriptedResponse::json(
                "401 Unauthorized",
                r#"{"error":{"code":401,"message":"Unauthorized"}}"#,
            )
        }
    });

    let rejected = client(&server.base_url(), Some(rejected_key), 2_000);
    let error = rejected
        .server_info()
        .expect_err("rejected key must fail authentication");
    assert!(matches!(error, Error::Authentication { .. }));
    assert_eq!(error.kind(), "authentication");
    assert!(!error.to_string().contains(rejected_key));
    assert!(!format!("{error:?}").contains(rejected_key));

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].header("x-api-key"), Some(rejected_key));

    let accepted = client(&server.base_url(), Some(expected_key), 2_000);
    let info = accepted
        .server_info()
        .expect("expected key should be accepted");
    assert_eq!(info.readiness, Readiness::Ready);
    server.assert_read_only();
}

#[test]
fn malformed_json_is_reported_as_invalid_response() {
    let server = ScriptedServer::start(|request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", "{not json"),
        "/printer/objects/list" => ScriptedResponse::json("200 OK", r#"{"result":{}}"#),
        _ => ScriptedResponse::json("404 Not Found", r#"{"error":{"code":404}}"#),
    });
    let client = client(&server.base_url(), None, 2_000);

    let info_error = client
        .server_info()
        .expect_err("malformed JSON should fail");
    assert!(matches!(info_error, Error::InvalidResponse { .. }));
    assert_eq!(info_error.kind(), "invalid_response");

    let objects_error = client
        .objects()
        .expect_err("missing objects field should fail");
    assert!(matches!(objects_error, Error::InvalidResponse { .. }));
    server.assert_read_only();
}

#[test]
fn redirect_is_rejected_without_contacting_target() {
    let target = ScriptedServer::start(|_| ScriptedResponse::json("200 OK", SERVER_INFO_JSON));
    let location = format!("{}/server/info", target.base_url());
    let redirecting = ScriptedServer::start(move |_| ScriptedResponse::redirect(location.clone()));

    let client = client(&redirecting.base_url(), None, 2_000);
    let error = client
        .server_info()
        .expect_err("redirect must not be followed");
    assert!(matches!(error, Error::InvalidResponse { .. }));
    assert!(error.to_string().contains("redirect"));

    assert_eq!(redirecting.requests().len(), 1);
    redirecting.assert_read_only();
    target.assert_read_only();
    assert!(
        target.requests().is_empty(),
        "redirect target must not be contacted"
    );
}

#[test]
fn slow_server_reports_timeout_within_deadline() {
    let server = ScriptedServer::start(|_| {
        ScriptedResponse::json("200 OK", SERVER_INFO_JSON).with_delay(Duration::from_millis(400))
    });
    let client = client(&server.base_url(), None, 60);

    let started = Instant::now();
    let error = client
        .server_info()
        .expect_err("slow response must time out");
    let elapsed = started.elapsed();

    assert!(matches!(error, Error::Timeout { .. }));
    assert_eq!(error.kind(), "timeout");
    assert!(
        elapsed < Duration::from_millis(350),
        "deadline was not enforced: {elapsed:?}"
    );
    server.assert_read_only();
}

#[test]
fn discovery_shares_one_deadline_across_requests() {
    let server = ScriptedServer::start(|request| {
        let body = match request.path.as_str() {
            "/server/info" => SERVER_INFO_JSON.to_string(),
            "/printer/objects/list" => OBJECT_LIST_JSON.to_string(),
            _ => r#"{"error":{"code":404}}"#.to_string(),
        };
        ScriptedResponse::json("200 OK", body).with_delay(Duration::from_millis(250))
    });
    let client = client(&server.base_url(), None, 400);

    let error = client
        .discover()
        .expect_err("second request should exhaust the shared deadline");
    assert!(matches!(error, Error::Timeout { .. }));

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/server/info");
    assert_eq!(requests[1].path, "/printer/objects/list");
    server.assert_read_only();
}

const STANDARD_OBJECTS_JSON: &str =
    r#"{"result":{"objects":["print_stats","virtual_sdcard","extruder","heater_bed"]}}"#;
const STANDARD_QUERY_PATH: &str =
    "/printer/objects/query?print_stats&virtual_sdcard&extruder&heater_bed";

fn scripted_status_server(objects_json: &'static str, query_json: &'static str) -> ScriptedServer {
    ScriptedServer::start(move |request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", SERVER_INFO_JSON),
        "/printer/objects/list" => ScriptedResponse::json("200 OK", objects_json),
        path if path.starts_with("/printer/objects/query?") => {
            ScriptedResponse::json("200 OK", query_json)
        }
        _ => ScriptedResponse::json("404 Not Found", r#"{"error":{"code":404}}"#),
    })
}

#[test]
fn status_reports_zero_progress_as_a_measurement() {
    let server = scripted_status_server(
        STANDARD_OBJECTS_JSON,
        r#"{"result":{"status":{"print_stats":{"state":"printing"},"virtual_sdcard":{"progress":0.0},"extruder":{"temperature":210.0},"heater_bed":{"temperature":60.0}}}}"#,
    );
    let client = client(&server.base_url(), None, 2_000);

    let status = client.status().expect("query status");
    assert_eq!(status.readiness, Readiness::Ready);
    assert_eq!(status.progress, Some(0.0));
    assert_eq!(status.nozzle_temperature, Some(210.0));
    assert_eq!(status.bed_temperature, Some(60.0));
    assert_eq!(status.chamber_temperature, None);

    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| (request.method.as_str(), request.path.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("GET", "/server/info"),
            ("GET", "/printer/objects/list"),
            ("GET", STANDARD_QUERY_PATH),
        ]
    );
    server.assert_read_only();
}

#[test]
fn status_reports_missing_chamber_sensor_as_unavailable() {
    let server = scripted_status_server(
        STANDARD_OBJECTS_JSON,
        r#"{"result":{"status":{"print_stats":{"state":"printing"},"virtual_sdcard":{"progress":0.5},"extruder":{"temperature":215.0},"heater_bed":{"temperature":65.0}}}}"#,
    );
    let client = client(&server.base_url(), None, 2_000);

    let status = client
        .status()
        .expect("query status without chamber sensor");
    assert_eq!(status.readiness, Readiness::Ready);
    assert_eq!(status.progress, Some(0.5));
    assert_eq!(status.chamber_temperature, None);

    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2].path, STANDARD_QUERY_PATH);
    assert!(!requests[2].path.contains("chamber"));
    server.assert_read_only();
}

#[test]
fn status_queries_discovered_chamber_sensor() {
    let objects_json = r#"{"result":{"objects":["print_stats","virtual_sdcard","extruder","heater_bed","temperature_sensor chamber"]}}"#;
    let query_json = r#"{"result":{"status":{"print_stats":{"state":"printing"},"virtual_sdcard":{"progress":0.75},"extruder":{"temperature":220.0},"heater_bed":{"temperature":70.0},"temperature_sensor chamber":{"temperature":38.5}}}}"#;
    let server = scripted_status_server(objects_json, query_json);
    let client = client(&server.base_url(), None, 2_000);

    let status = client.status().expect("query status with chamber sensor");
    assert_eq!(status.chamber_temperature, Some(38.5));

    let requests = server.requests();
    assert_eq!(
        requests[2].path,
        "/printer/objects/query?print_stats&virtual_sdcard&extruder&heater_bed&temperature_sensor%20chamber"
    );
    server.assert_read_only();
}

#[test]
fn status_queries_only_discovered_supported_objects() {
    let objects_json = r#"{"result":{"objects":["print_stats","virtual_sdcard","vendor_sensor"]}}"#;
    let query_json = r#"{"result":{"status":{"print_stats":{"state":"printing"},"virtual_sdcard":{"progress":0.25}}}}"#;
    let server = scripted_status_server(objects_json, query_json);
    let client = client(&server.base_url(), None, 2_000);

    let status = client.status().expect("query partial status");
    assert_eq!(status.readiness, Readiness::Ready);
    assert_eq!(status.progress, Some(0.25));
    assert_eq!(status.nozzle_temperature, None);
    assert_eq!(status.bed_temperature, None);
    assert_eq!(status.chamber_temperature, None);

    let requests = server.requests();
    assert_eq!(
        requests[2].path,
        "/printer/objects/query?print_stats&virtual_sdcard"
    );
    server.assert_read_only();
}

#[test]
fn status_treats_null_and_missing_fields_as_unavailable() {
    let server = scripted_status_server(
        STANDARD_OBJECTS_JSON,
        r#"{"result":{"status":{"print_stats":{"state":"printing"},"virtual_sdcard":{},"extruder":{"temperature":null},"heater_bed":{"temperature":55.0}}}}"#,
    );
    let client = client(&server.base_url(), None, 2_000);

    let status = client.status().expect("query partial fields");
    assert_eq!(status.progress, None);
    assert_eq!(status.nozzle_temperature, None);
    assert_eq!(status.bed_temperature, Some(55.0));
    assert_eq!(status.chamber_temperature, None);
    server.assert_read_only();
}

#[test]
fn status_non_ready_skips_telemetry_queries() {
    let server = MockServer::start(KlipperState::Starting);
    let client = client(&server.base_url(), None, 2_000);

    let status = client.status().expect("read starting status");
    assert_eq!(status.readiness, Readiness::Starting);
    assert_eq!(status.progress, None);
    assert_eq!(status.nozzle_temperature, None);
    assert_eq!(status.bed_temperature, None);
    assert_eq!(status.chamber_temperature, None);

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/server/info");
    assert!(requests.iter().all(|request| !request.is_telemetry()));
    server.assert_read_only();
}
