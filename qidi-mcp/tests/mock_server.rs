mod support;

use qidi_mcp::model::Readiness;
use serde_json::Value;
use support::{KlipperState, MockServer, http_get};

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
}

#[test]
fn records_requests_and_clears_log() {
    let server = MockServer::start(KlipperState::Ready);
    let (status, _) = http_get(&server.base_url(), "/server/info");
    assert_eq!(status, 200);
    assert_eq!(server.requests().len(), 1);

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
