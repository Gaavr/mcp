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
}
