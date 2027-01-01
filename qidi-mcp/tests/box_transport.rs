mod support;

use qidi_mcp::box_status::BoxStatus;
use qidi_mcp::config::{ConfigFile, PrinterConfig};
use qidi_mcp::moonraker::MoonrakerClient;
use qidi_mcp::services::Services;
use serde_json::Value;
use support::{ScriptedResponse, ScriptedServer, TempConfig};

const READY_INFO: &str = r#"{"result":{"klippy_connected":true,"klippy_state":"ready","warnings":[],"failed_components":[]}}"#;
const STARTING_INFO: &str = r#"{"result":{"klippy_connected":false,"klippy_state":"startup","warnings":[],"failed_components":[]}}"#;
const BOX_OBJECTS: &str = r#"{"result":{"objects":["print_stats","box_extras"]}}"#;
const PLAIN_OBJECTS: &str = r#"{"result":{"objects":["print_stats","extruder"]}}"#;
const BOX_QUERY_PATH: &str = "/printer/objects/query?box_extras=boxes,loaded_slot,auto_refill";

fn printer_config(base_url: &str) -> PrinterConfig {
    let contents = format!("[printer]\nbase_url = \"{base_url}\"\ntimeout_ms = 2000\n");
    let temp = TempConfig::new(&contents);
    let config = ConfigFile::new(temp.path());
    config.printer().expect("valid printer config")
}

fn client(base_url: &str) -> MoonrakerClient {
    MoonrakerClient::new(&printer_config(base_url)).expect("construct Moonraker client")
}

fn observed_box_query() -> String {
    let slots = serde_json::to_string(&serde_json::json!([
        {"index": 0, "info_from_rfid": 0, "read_rfid_state": 0},
        {"index": 1, "info_from_rfid": 0, "read_rfid_state": 0},
        {"index": 2, "info_from_rfid": 0, "read_rfid_state": 0},
        {"index": 3, "info_from_rfid": 0, "read_rfid_state": 0},
    ]))
    .expect("serialize slots");
    format!(
        r#"{{"result":{{"status":{{"box_extras":{{"boxes":[
        {{"is_online":1,"aht20_temp":24.48,"aht20_humidity":31,"box_target_temp":0,"dry_state":0,"box_inserted_0":1,"box_inserted_1":0,"box_inserted_2":0,"box_inserted_3":0,"filament_inserted_0":1,"filament_inserted_1":0,"filament_inserted_2":0,"filament_inserted_3":0,"slots":{slots}}},
        {{"is_online":0}},
        {{"is_online":0}},
        {{"is_online":0}}
        ],"loaded_slot":"slot16","auto_refill":[]}}}}}}}}"#
    )
}

#[test]
fn box_status_queries_only_discovered_box_extras_fields() {
    let body = observed_box_query();
    let server = ScriptedServer::start(move |request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", READY_INFO),
        "/printer/objects/list" => ScriptedResponse::json("200 OK", BOX_OBJECTS),
        BOX_QUERY_PATH => ScriptedResponse::json("200 OK", body.clone()),
        _ => ScriptedResponse::json("404 Not Found", r#"{"error":{"code":404}}"#),
    });

    let status = client(&server.base_url()).box_status().expect("box status");
    assert!(status.available);
    assert_eq!(status.loaded_slot, None);
    assert_eq!(status.auto_refill, Some(Vec::new()));
    assert_eq!(status.boxes.len(), 1);

    let first = &status.boxes[0];
    assert_eq!(first.index, 0);
    assert_eq!(first.online, Some(true));
    assert_eq!(first.temperature, Some(24.48));
    assert_eq!(first.humidity, Some(31.0));
    assert_eq!(first.target, Some(0.0));
    assert_eq!(first.dry_state, Some(0));
    assert_eq!(first.slots.len(), 4);
    for (position, slot) in first.slots.iter().enumerate() {
        assert_eq!(slot.index, position as u8);
        assert_eq!(slot.inserted, Some(position == 0));
        assert_eq!(slot.filament_inserted, Some(position == 0));
        assert_eq!(slot.rfid_state, Some(0));
        assert_eq!(slot.from_rfid, Some(false));
    }

    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| (request.method.as_str(), request.path.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("GET", "/server/info"),
            ("GET", "/printer/objects/list"),
            ("GET", BOX_QUERY_PATH),
        ]
    );
    server.assert_read_only();
}

#[test]
fn box_status_not_ready_returns_default_without_query() {
    let server = ScriptedServer::start(|request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", STARTING_INFO),
        _ => ScriptedResponse::json("503 Service Unavailable", r#"{"error":{"code":503}}"#),
    });

    let status = client(&server.base_url()).box_status().expect("box status");
    assert_eq!(status, BoxStatus::default());
    assert!(!status.available);
    assert!(status.boxes.is_empty());

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/server/info");
    server.assert_read_only();
}

#[test]
fn box_status_without_box_extras_returns_default_without_query() {
    let server = ScriptedServer::start(|request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", READY_INFO),
        "/printer/objects/list" => ScriptedResponse::json("200 OK", PLAIN_OBJECTS),
        _ => ScriptedResponse::json("404 Not Found", r#"{"error":{"code":404}}"#),
    });

    let status = client(&server.base_url()).box_status().expect("box status");
    assert_eq!(status, BoxStatus::default());
    assert!(!status.available);

    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.path.as_str())
            .collect::<Vec<_>>(),
        vec!["/server/info", "/printer/objects/list"]
    );
    server.assert_read_only();
}

#[test]
fn services_box_status_reads_same_bounded_query() {
    let body = observed_box_query();
    let server = ScriptedServer::start(move |request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", READY_INFO),
        "/printer/objects/list" => ScriptedResponse::json("200 OK", BOX_OBJECTS),
        BOX_QUERY_PATH => ScriptedResponse::json("200 OK", body.clone()),
        _ => ScriptedResponse::json("404 Not Found", r#"{"error":{"code":404}}"#),
    });
    let config = format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 2000\n",
        server.base_url()
    );
    let temp = TempConfig::new(&config);

    let status = Services::local(temp.path())
        .box_status()
        .expect("services box status");
    assert!(status.available);
    assert_eq!(status.boxes.len(), 1);
    assert_eq!(status.boxes[0].index, 0);

    let requests = server.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2].path, BOX_QUERY_PATH);
    assert!(requests.iter().all(|request| request.method == "GET"));
    server.assert_read_only();
}

#[test]
fn box_status_unknown_values_remain_null() {
    let response = r#"{"result":{"status":{"box_extras":{"boxes":[{"is_online":"yes","aht20_temp":"hot","aht20_humidity":null,"box_target_temp":"warm","dry_state":"dry","slots":[{"index":0,"info_from_rfid":"x","read_rfid_state":"unknown"}]}],"loaded_slot":"slot2","auto_refill":"all"}}}}"#;
    let server = ScriptedServer::start(move |request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", READY_INFO),
        "/printer/objects/list" => ScriptedResponse::json("200 OK", BOX_OBJECTS),
        BOX_QUERY_PATH => ScriptedResponse::json("200 OK", response),
        _ => ScriptedResponse::json("404 Not Found", r#"{"error":{"code":404}}"#),
    });

    let status = client(&server.base_url()).box_status().expect("box status");
    assert!(status.available);
    assert_eq!(status.loaded_slot, Some(2));
    assert_eq!(status.auto_refill, None);
    assert_eq!(status.boxes.len(), 1);
    assert_eq!(status.boxes[0].online, None);
    assert_eq!(status.boxes[0].temperature, None);
    assert_eq!(status.boxes[0].humidity, None);
    assert_eq!(status.boxes[0].target, None);
    assert_eq!(status.boxes[0].dry_state, None);
    assert_eq!(status.boxes[0].slots[0].from_rfid, None);
    assert_eq!(status.boxes[0].slots[0].rfid_state, None);

    let parsed: Value = serde_json::from_str(response).expect("response JSON");
    assert!(parsed["result"]["status"]["box_extras"].is_object());
}
