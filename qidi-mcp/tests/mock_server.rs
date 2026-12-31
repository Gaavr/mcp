mod support;

use qidi_mcp::model::Readiness;
use serde_json::Value;
use support::{KlipperState, MockServer, RecordedRequest, assert_read_only_requests, http_get};

/// Minimal status flow: check readiness first and query telemetry only when ready.
fn probe_readiness_and_telemetry(base_url: &str) -> (Readiness, u16) {
    let (status, body) = http_get(base_url, "/server/info");
    assert_eq!(status, 200);
    let info: Value = serde_json::from_str(&body).expect("server info JSON");
    let readiness = match info["result"]["klippy_state"].as_str() {
        Some("ready") => Readiness::Ready,
        Some("startup") => Readiness::Starting,
        Some("disconnected") => Readiness::Disconnected,
        other => panic!("unexpected klippy_state: {other:?}"),
    };

    if readiness != Readiness::Ready {
        return (readiness, status);
    }

    let (list_status, _) = http_get(base_url, "/printer/objects/list");
    assert_eq!(list_status, 200);
    let (query_status, _) = http_get(
        base_url,
        "/printer/objects/query?print_stats&virtual_sdcard&extruder&heater_bed",
    );
    assert_eq!(query_status, 200);
    (readiness, query_status)
}

#[test]
fn ready_state_exposes_server_info_and_telemetry() {
    let server = MockServer::start(KlipperState::Ready);
    assert_eq!(server.state(), KlipperState::Ready);

    let (readiness, query_status) = probe_readiness_and_telemetry(&server.base_url());
    assert_eq!(readiness, Readiness::Ready);
    assert_eq!(query_status, 200);

    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.path.as_str())
            .collect::<Vec<_>>(),
        vec![
            "/server/info",
            "/printer/objects/list",
            "/printer/objects/query?print_stats&virtual_sdcard&extruder&heater_bed",
        ]
    );
    assert!(requests.iter().all(|request| request.method == "GET"));
    server.assert_read_only();
}

#[test]
fn starting_state_skips_telemetry_queries() {
    let server = MockServer::start(KlipperState::Starting);

    let (readiness, status) = probe_readiness_and_telemetry(&server.base_url());
    assert_eq!(status, 200);
    assert_eq!(readiness, Readiness::Starting);
    assert_eq!(server.state().readiness(), readiness);

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/server/info");
    assert!(requests.iter().all(|request| !request.is_telemetry()));
    server.assert_read_only();
}

#[test]
fn disconnected_state_skips_telemetry_queries() {
    let server = MockServer::start(KlipperState::Disconnected);

    let (readiness, status) = probe_readiness_and_telemetry(&server.base_url());
    assert_eq!(status, 200);
    assert_eq!(readiness, Readiness::Disconnected);
    assert_eq!(server.state().readiness(), readiness);

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/server/info");
    assert!(requests.iter().all(|request| !request.is_telemetry()));
    server.assert_read_only();
}

#[test]
fn records_requests_and_clears_log() {
    let server = MockServer::start(KlipperState::Ready);
    let (status, _) = http_get(&server.base_url(), "/server/info");
    assert_eq!(status, 200);
    assert_eq!(server.requests().len(), 1);
    server.assert_read_only();

    server.clear_requests();
    assert!(server.requests().is_empty());
}

#[test]
fn non_ready_telemetry_route_is_unavailable() {
    let server = MockServer::start(KlipperState::Starting);
    let (status, body) = http_get(&server.base_url(), "/printer/objects/query?print_stats");
    assert_eq!(status, 503);
    let error: Value = serde_json::from_str(&body).expect("error JSON");
    assert_eq!(error["error"]["code"], 503);

    let (status, _) = http_get(&server.base_url(), "/unknown");
    assert_eq!(status, 404);
}

fn recorded(method: &str, path: &str, host: &str) -> RecordedRequest {
    RecordedRequest {
        method: method.to_string(),
        path: path.to_string(),
        headers: vec![("host".to_string(), host.to_string())],
    }
}

#[test]
fn read_only_guard_accepts_allowed_get_route() {
    let requests = vec![recorded(
        "GET",
        "/printer/objects/query?print_stats",
        "127.0.0.1:7125",
    )];
    assert_read_only_requests(&requests, "127.0.0.1:7125");
}

#[test]
#[should_panic(expected = "is a write")]
fn read_only_guard_rejects_write_methods() {
    let requests = vec![recorded("POST", "/printer/objects/query", "127.0.0.1:7125")];
    assert_read_only_requests(&requests, "127.0.0.1:7125");
}

#[test]
#[should_panic(expected = "upload")]
fn read_only_guard_rejects_uploads() {
    let requests = vec![recorded("GET", "/server/files/upload", "127.0.0.1:7125")];
    assert_read_only_requests(&requests, "127.0.0.1:7125");
}

#[test]
#[should_panic(expected = "not an allowed read-only route")]
fn read_only_guard_rejects_other_routes() {
    let requests = vec![recorded("GET", "/printer/emergency_stop", "127.0.0.1:7125")];
    assert_read_only_requests(&requests, "127.0.0.1:7125");
}

#[test]
#[should_panic(expected = "another host")]
fn read_only_guard_rejects_requests_addressed_to_another_host() {
    let requests = vec![recorded("GET", "/server/info", "192.0.2.10:7125")];
    assert_read_only_requests(&requests, "127.0.0.1:7125");
}

#[test]
#[should_panic(expected = "another host")]
fn read_only_guard_rejects_absolute_redirect_to_another_host() {
    let requests = vec![recorded(
        "GET",
        "http://192.0.2.10:7125/server/info",
        "127.0.0.1:7125",
    )];
    assert_read_only_requests(&requests, "127.0.0.1:7125");
}
