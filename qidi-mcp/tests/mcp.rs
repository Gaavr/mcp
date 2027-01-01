mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use qidi_mcp::mcp::{ServeError, serve_with};
use qidi_mcp::model::{
    Error, PresetKind, PresetOrigin, PresetSummary, PrinterStatus, ProfileDiagnostic, ProfileList,
    Readiness, Slicer,
};
use qidi_mcp::services::{PrinterStatusService, ProfileListService, Services};
use serde_json::{Value, json};
use support::{ScriptedResponse, ScriptedServer, TempConfig};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

fn serve_command() -> Command {
    let config = std::env::temp_dir().join(format!(
        "qidi-mcp-mcp-test-missing-{}.toml",
        std::process::id()
    ));
    let mut command = Command::new(env!("CARGO_BIN_EXE_qidic"));
    command
        .args(["serve", "--config"])
        .arg(config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn wait_for_exit(mut child: Child, timeout: Duration) -> ExitStatus {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("poll qidic serve") {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("qidic serve did not exit after stdin closed");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn initialize_request() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "qidi-mcp-test", "version": "0.1.0"}
        }
    })
}

fn assert_initialize_response(response: &Value) {
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], 1);
    let result = response["result"]
        .as_object()
        .expect("initialize result object");
    assert_eq!(result["protocolVersion"], "2025-11-25");
    assert_eq!(result["serverInfo"]["name"], "qidic");
    assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(result["capabilities"], json!({"tools": {}}));
}

type ClientWriter = tokio::io::WriteHalf<tokio::io::DuplexStream>;
type ClientReader = tokio::io::BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>;

async fn start_injected_server(
    services: Services,
) -> (
    ClientWriter,
    ClientReader,
    tokio::task::JoinHandle<Result<(), ServeError>>,
) {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let (server_reader, server_writer) = tokio::io::split(server);
    let task = tokio::spawn(serve_with(services, server_reader, server_writer));

    let (client_read, mut client_write) = tokio::io::split(client);
    let mut reader = tokio::io::BufReader::new(client_read);

    let initialize = format!("{}\n", initialize_request());
    client_write
        .write_all(initialize.as_bytes())
        .await
        .expect("write initialize");
    client_write.flush().await.expect("flush initialize");

    let mut line = String::new();
    reader
        .read_line(&mut line)
        .await
        .expect("read initialize response");
    let response: Value = serde_json::from_str(line.trim_end()).expect("initialize response JSON");
    assert_initialize_response(&response);

    let initialized = format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    );
    client_write
        .write_all(initialized.as_bytes())
        .await
        .expect("write initialized notification");
    client_write
        .flush()
        .await
        .expect("flush initialized notification");

    (client_write, reader, task)
}

async fn send_request(
    writer: &mut ClientWriter,
    reader: &mut ClientReader,
    request: Value,
) -> Value {
    let line = format!("{}\n", request);
    writer
        .write_all(line.as_bytes())
        .await
        .expect("write request");
    writer.flush().await.expect("flush request");

    loop {
        let mut response_line = String::new();
        let read =
            tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut response_line))
                .await
                .expect("response timeout")
                .expect("read response");
        assert!(read > 0, "server closed before responding");
        let value: Value = serde_json::from_str(response_line.trim_end())
            .unwrap_or_else(|error| panic!("non-protocol stdout line {response_line:?}: {error}"));
        if value.get("id").is_some() {
            return value;
        }
    }
}

async fn stop_server(
    writer: ClientWriter,
    reader: ClientReader,
    task: tokio::task::JoinHandle<Result<(), ServeError>>,
) {
    drop(writer);
    drop(reader);
    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("server task timeout")
        .expect("server task join");
    assert!(result.is_ok(), "serve_with failed: {:?}", result.err());
}

#[test]
fn serve_initializes_over_stdio_and_exits_cleanly_on_eof() {
    let mut child = serve_command().spawn().expect("spawn qidic serve");
    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let stderr = child.stderr.take().expect("child stderr");
    let mut reader = BufReader::new(stdout);

    writeln!(stdin, "{}", initialize_request()).expect("write initialize");
    stdin.flush().expect("flush initialize");

    let mut line = String::new();
    reader
        .read_line(&mut line)
        .expect("read initialize response");
    let response: Value = serde_json::from_str(line.trim_end()).expect("initialize response JSON");
    assert_initialize_response(&response);

    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .expect("write initialized notification");
    stdin.flush().expect("flush initialized notification");
    drop(stdin);

    let status = wait_for_exit(child, Duration::from_secs(5));
    assert!(status.success(), "expected success, got {status:?}");

    let mut trailing = String::new();
    reader
        .read_to_string(&mut trailing)
        .expect("read remaining stdout");
    assert!(
        trailing.is_empty(),
        "unexpected stdout after EOF: {trailing}"
    );

    let mut stderr_text = String::new();
    BufReader::new(stderr)
        .read_to_string(&mut stderr_text)
        .expect("read stderr");
    assert!(stderr_text.contains("serving MCP over stdio"));
}

#[test]
fn serve_exits_cleanly_on_eof_before_initialization() {
    let mut child = serve_command().spawn().expect("spawn qidic serve");
    let stdin = child.stdin.take().expect("child stdin");
    let mut stdout = child.stdout.take().expect("child stdout");
    let mut stderr = child.stderr.take().expect("child stderr");
    drop(stdin);

    let status = wait_for_exit(child, Duration::from_secs(5));
    assert!(status.success(), "expected success, got {status:?}");

    let mut stdout_text = String::new();
    stdout
        .read_to_string(&mut stdout_text)
        .expect("read stdout");
    assert!(
        stdout_text.is_empty(),
        "stdout was not empty: {stdout_text}"
    );

    let mut stderr_text = String::new();
    stderr
        .read_to_string(&mut stderr_text)
        .expect("read stderr");
    assert!(stderr_text.contains("serving MCP over stdio"));
}

#[test]
fn serve_writes_only_protocol_messages_to_stdout() {
    let mut child = serve_command().spawn().expect("spawn qidic serve");
    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let stderr = child.stderr.take().expect("child stderr");
    let mut reader = BufReader::new(stdout);

    writeln!(stdin, "{}", initialize_request()).expect("write initialize");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .expect("write initialized notification");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})
    )
    .expect("write ping");
    stdin.flush().expect("flush requests");

    let mut lines = Vec::new();
    for expected_id in [1, 2] {
        let mut line = String::new();
        reader.read_line(&mut line).expect("read protocol line");
        let value: Value = serde_json::from_str(line.trim_end())
            .unwrap_or_else(|error| panic!("non-protocol stdout line {line:?}: {error}"));
        assert_eq!(value["jsonrpc"], "2.0");
        assert_eq!(value["id"], expected_id);
        lines.push(value);
    }
    assert_initialize_response(&lines[0]);
    assert_eq!(lines[1]["result"], json!({}));

    drop(stdin);
    let status = wait_for_exit(child, Duration::from_secs(5));
    assert!(status.success(), "expected success, got {status:?}");

    let mut trailing = String::new();
    reader
        .read_to_string(&mut trailing)
        .expect("read remaining stdout");
    assert!(trailing.is_empty(), "extra stdout output: {trailing}");

    let mut stderr_text = String::new();
    BufReader::new(stderr)
        .read_to_string(&mut stderr_text)
        .expect("read stderr");
    assert!(stderr_text.contains("serving MCP over stdio"));
}

struct FakePrinterStatus;

impl PrinterStatusService for FakePrinterStatus {
    fn status(&self) -> Result<PrinterStatus, Error> {
        Ok(PrinterStatus {
            readiness: Readiness::Ready,
            progress: Some(0.0),
            nozzle_temperature: None,
            bed_temperature: None,
            chamber_temperature: None,
        })
    }
}

struct FakeProfileList;

impl ProfileListService for FakeProfileList {
    fn list(&self) -> Result<ProfileList, Error> {
        Ok(ProfileList {
            presets: Vec::new(),
            diagnostics: Vec::new(),
        })
    }
}

#[tokio::test]
async fn serve_with_uses_injected_test_services() {
    let services = Services::new(FakePrinterStatus, FakeProfileList);
    assert_eq!(
        services.printer_status().expect("fake status").readiness,
        Readiness::Ready
    );
    assert!(
        services
            .profiles_list()
            .expect("fake profiles")
            .presets
            .is_empty()
    );

    let (client, server) = tokio::io::duplex(64 * 1024);
    let (server_reader, server_writer) = tokio::io::split(server);
    let task = tokio::spawn(serve_with(services, server_reader, server_writer));

    let (client_read, mut client_write) = tokio::io::split(client);
    let mut reader = tokio::io::BufReader::new(client_read);

    let initialize = format!("{}\n", initialize_request());
    client_write
        .write_all(initialize.as_bytes())
        .await
        .expect("write initialize");
    client_write.flush().await.expect("flush initialize");

    let mut line = String::new();
    reader
        .read_line(&mut line)
        .await
        .expect("read initialize response");
    let response: Value = serde_json::from_str(line.trim_end()).expect("initialize response JSON");
    assert_initialize_response(&response);

    drop(client_write);
    drop(reader);

    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("server task timeout")
        .expect("server task join");
    assert!(result.is_ok(), "serve_with failed: {:?}", result.err());
}

struct SamplePrinterStatus;

impl PrinterStatusService for SamplePrinterStatus {
    fn status(&self) -> Result<PrinterStatus, Error> {
        Ok(PrinterStatus {
            readiness: Readiness::Ready,
            progress: Some(0.0),
            nozzle_temperature: Some(210.0),
            bed_temperature: Some(60.0),
            chamber_temperature: None,
        })
    }
}

struct SampleProfileList;

impl ProfileListService for SampleProfileList {
    fn list(&self) -> Result<ProfileList, Error> {
        Ok(ProfileList {
            presets: vec![
                PresetSummary {
                    slicer: Slicer::QidiStudio,
                    kind: PresetKind::Machine,
                    origin: PresetOrigin::User,
                    id: "machine/Q2.json".to_string(),
                    name: "Q2".to_string(),
                },
                PresetSummary {
                    slicer: Slicer::OrcaSlicer,
                    kind: PresetKind::Process,
                    origin: PresetOrigin::Bundled,
                    id: "process/0.20.json".to_string(),
                    name: "0.20mm".to_string(),
                },
            ],
            diagnostics: vec![ProfileDiagnostic {
                slicer: Slicer::OrcaSlicer,
                origin: PresetOrigin::User,
                kind: None,
                id: "broken.json".to_string(),
                message: "invalid JSON".to_string(),
            }],
        })
    }
}

fn assert_structured_tool_result(response: &Value, expected: &Value) {
    assert!(
        response.get("error").is_none(),
        "unexpected error: {response}"
    );
    let result = response["result"].as_object().expect("tool result object");
    assert_eq!(result["isError"], false);
    assert_eq!(&result["structuredContent"], expected);
    let content = result["content"].as_array().expect("tool content array");
    assert_eq!(content.len(), 1);
    let text = content[0]["text"].as_str().expect("tool text content");
    let decoded: Value = serde_json::from_str(text).expect("tool text JSON");
    assert_eq!(&decoded, expected);
}

#[tokio::test]
async fn tools_list_exposes_exact_read_only_tools() {
    let services = Services::new(SamplePrinterStatus, SampleProfileList);
    let (mut writer, mut reader, task) = start_injected_server(services).await;

    let response = send_request(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
    )
    .await;

    assert_eq!(response["id"], 2);
    assert_eq!(
        response["result"],
        json!({
            "tools": [
                {
                    "name": "printer_status",
                    "description": "Read the configured printer status.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {},
                        "additionalProperties": false
                    }
                },
                {
                    "name": "box_status",
                    "description": "Read QIDI Box telemetry from the configured printer.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {},
                        "additionalProperties": false
                    }
                },
                {
                    "name": "profiles_list",
                    "description": "List local QIDI Studio and OrcaSlicer profiles.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {},
                        "additionalProperties": false
                    }
                },
                {
                    "name": "profiles_compare",
                    "description": "Compare two explicitly selected local QIDI Studio or OrcaSlicer presets offline.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "left": {
                                "type": "object",
                                "properties": {
                                    "slicer": {
                                        "type": "string",
                                        "enum": ["qidi_studio", "orca_slicer"]
                                    },
                                    "kind": {
                                        "type": "string",
                                        "enum": ["machine", "process", "filament"]
                                    },
                                    "origin": {
                                        "type": "string",
                                        "enum": ["bundled", "user"]
                                    },
                                    "id": {
                                        "type": "string"
                                    }
                                },
                                "required": ["slicer", "kind", "id"],
                                "additionalProperties": false
                            },
                            "right": {
                                "type": "object",
                                "properties": {
                                    "slicer": {
                                        "type": "string",
                                        "enum": ["qidi_studio", "orca_slicer"]
                                    },
                                    "kind": {
                                        "type": "string",
                                        "enum": ["machine", "process", "filament"]
                                    },
                                    "origin": {
                                        "type": "string",
                                        "enum": ["bundled", "user"]
                                    },
                                    "id": {
                                        "type": "string"
                                    }
                                },
                                "required": ["slicer", "kind", "id"],
                                "additionalProperties": false
                            }
                        },
                        "required": ["left", "right"],
                        "additionalProperties": false
                    }
                }
            ]
        })
    );

    stop_server(writer, reader, task).await;
}

#[tokio::test]
async fn tools_return_injected_service_data() {
    let services = Services::new(SamplePrinterStatus, SampleProfileList);
    let (mut writer, mut reader, task) = start_injected_server(services).await;

    let status_response = send_request(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "printer_status"}
        }),
    )
    .await;
    assert_structured_tool_result(
        &status_response,
        &json!({
            "readiness": "ready",
            "progress": 0.0,
            "nozzle_temperature": 210.0,
            "bed_temperature": 60.0,
            "chamber_temperature": null
        }),
    );

    let profiles_response = send_request(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "profiles_list", "arguments": {}}
        }),
    )
    .await;
    assert_structured_tool_result(
        &profiles_response,
        &json!({
            "presets": [
                {
                    "slicer": "qidi_studio",
                    "kind": "machine",
                    "origin": "user",
                    "id": "machine/Q2.json",
                    "name": "Q2"
                },
                {
                    "slicer": "orca_slicer",
                    "kind": "process",
                    "origin": "bundled",
                    "id": "process/0.20.json",
                    "name": "0.20mm"
                }
            ],
            "diagnostics": [
                {
                    "slicer": "orca_slicer",
                    "origin": "user",
                    "kind": null,
                    "id": "broken.json",
                    "message": "invalid JSON"
                }
            ]
        }),
    );

    stop_server(writer, reader, task).await;
}

const READY_INFO: &str = r#"{"result":{"klippy_connected":true,"klippy_state":"ready","warnings":[],"failed_components":[]}}"#;
const BOX_OBJECTS: &str = r#"{"result":{"objects":["print_stats","box_extras"]}}"#;
const BOX_QUERY_PATH: &str = "/printer/objects/query?box_extras=boxes,loaded_slot,auto_refill";

fn observed_box_query() -> String {
    let slots = serde_json::to_string(&json!([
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

fn expected_box_status() -> Value {
    json!({
        "available": true,
        "loaded_slot": null,
        "auto_refill": [],
        "boxes": [
            {
                "index": 0,
                "online": true,
                "temperature": 24.48,
                "humidity": 31.0,
                "target": 0.0,
                "dry_state": 0,
                "slots": [
                    {
                        "index": 0,
                        "inserted": true,
                        "filament_inserted": true,
                        "rfid_state": 0,
                        "from_rfid": false
                    },
                    {
                        "index": 1,
                        "inserted": false,
                        "filament_inserted": false,
                        "rfid_state": 0,
                        "from_rfid": false
                    },
                    {
                        "index": 2,
                        "inserted": false,
                        "filament_inserted": false,
                        "rfid_state": 0,
                        "from_rfid": false
                    },
                    {
                        "index": 3,
                        "inserted": false,
                        "filament_inserted": false,
                        "rfid_state": 0,
                        "from_rfid": false
                    }
                ]
            }
        ]
    })
}

#[tokio::test]
async fn box_status_tool_returns_synthetic_telemetry_without_arguments() {
    let body = observed_box_query();
    let server = ScriptedServer::start(move |request| match request.path.as_str() {
        "/server/info" => ScriptedResponse::json("200 OK", READY_INFO),
        "/printer/objects/list" => ScriptedResponse::json("200 OK", BOX_OBJECTS),
        BOX_QUERY_PATH => ScriptedResponse::json("200 OK", body.clone()),
        _ => ScriptedResponse::json("404 Not Found", r#"{"error":{"code":404}}"#),
    });
    let config = TempConfig::new(&format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 2000\n",
        server.base_url()
    ));
    let services = Services::local(config.path());
    let (mut writer, mut reader, task) = start_injected_server(services).await;

    let response = send_request(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "box_status"}
        }),
    )
    .await;
    assert_structured_tool_result(&response, &expected_box_status());

    let empty_arguments = send_request(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "box_status", "arguments": {}}
        }),
    )
    .await;
    assert_structured_tool_result(&empty_arguments, &expected_box_status());

    let requests = server.requests();
    assert_eq!(requests.len(), 6);
    assert!(requests.iter().all(|request| request.method == "GET"));
    assert_eq!(requests[0].path, "/server/info");
    assert_eq!(requests[1].path, "/printer/objects/list");
    assert_eq!(requests[2].path, BOX_QUERY_PATH);
    server.assert_read_only();

    stop_server(writer, reader, task).await;
}

struct CountingPrinterStatus {
    calls: Arc<AtomicUsize>,
}

impl PrinterStatusService for CountingPrinterStatus {
    fn status(&self) -> Result<PrinterStatus, Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(PrinterStatus {
            readiness: Readiness::Ready,
            progress: None,
            nozzle_temperature: None,
            bed_temperature: None,
            chamber_temperature: None,
        })
    }
}

struct CountingProfileList {
    calls: Arc<AtomicUsize>,
}

impl ProfileListService for CountingProfileList {
    fn list(&self) -> Result<ProfileList, Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(ProfileList {
            presets: Vec::new(),
            diagnostics: Vec::new(),
        })
    }
}

#[tokio::test]
async fn tools_reject_caller_supplied_urls_paths_and_commands() {
    let status_calls = Arc::new(AtomicUsize::new(0));
    let profile_calls = Arc::new(AtomicUsize::new(0));
    let services = Services::new(
        CountingPrinterStatus {
            calls: Arc::clone(&status_calls),
        },
        CountingProfileList {
            calls: Arc::clone(&profile_calls),
        },
    );
    let (mut writer, mut reader, task) = start_injected_server(services).await;

    let cases = [
        ("printer_status", "url", "http://192.0.2.1:7125"),
        ("printer_status", "path", "/tmp/private-profiles"),
        ("printer_status", "command", "systemctl restart moonraker"),
        ("box_status", "url", "http://192.0.2.1:7125"),
        ("box_status", "path", "/tmp/private-box"),
        ("box_status", "command", "systemctl restart moonraker"),
        ("profiles_list", "url", "file:///etc/passwd"),
        ("profiles_list", "path", "/Users/example/profiles"),
        ("profiles_list", "command", "python3 -c print(1)"),
    ];
    for (index, (tool, key, value)) in cases.into_iter().enumerate() {
        let id = 2 + index as u64;
        let response = send_request(
            &mut writer,
            &mut reader,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": {
                    "name": tool,
                    "arguments": {key: value}
                }
            }),
        )
        .await;
        assert_eq!(response["id"], id);
        assert!(
            response.get("error").is_none(),
            "unexpected error: {response}"
        );
        let result = &response["result"];
        assert_eq!(
            result["isError"], true,
            "arguments were accepted: {response}"
        );
        let text = result["content"][0]["text"]
            .as_str()
            .expect("tool error text");
        assert!(
            text.contains("does not accept arguments"),
            "unexpected error: {text}"
        );
        assert!(!text.contains(value), "argument value echoed: {text}");
        assert_eq!(status_calls.load(Ordering::SeqCst), 0);
        assert_eq!(profile_calls.load(Ordering::SeqCst), 0);
    }

    let unknown = send_request(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {"name": "exec", "arguments": {"command": "id"}}
        }),
    )
    .await;
    assert_eq!(unknown["error"]["code"], -32602);
    assert_eq!(unknown["error"]["message"], "tool not found");

    stop_server(writer, reader, task).await;
}

#[tokio::test]
async fn profiles_compare_rejects_caller_supplied_locations_without_running_comparison() {
    let status_calls = Arc::new(AtomicUsize::new(0));
    let profile_calls = Arc::new(AtomicUsize::new(0));
    let services = Services::new(
        CountingPrinterStatus {
            calls: Arc::clone(&status_calls),
        },
        CountingProfileList {
            calls: Arc::clone(&profile_calls),
        },
    );
    let (mut writer, mut reader, task) = start_injected_server(services).await;

    let left = json!({
        "slicer": "qidi_studio",
        "kind": "process",
        "origin": "user",
        "id": "process/left"
    });
    let right = json!({
        "slicer": "orca_slicer",
        "kind": "process",
        "origin": "user",
        "id": "process/right"
    });
    let overrides = [
        ("root", json!("/tmp/caller-root")),
        ("roots", json!(["/tmp/caller-roots"])),
        ("path", json!("/tmp/caller-path.json")),
        ("url", json!("http://192.0.2.1:7125")),
        ("command", json!("systemctl restart moonraker")),
        ("config", json!("/tmp/caller-config.toml")),
        ("config_path", json!("/tmp/caller-config-path.toml")),
        (
            "profiles",
            json!({"qidi_studio_roots": ["/tmp/caller-profiles"]}),
        ),
    ];
    for (index, (key, value)) in overrides.iter().enumerate() {
        let id = 2 + index as u64;
        let mut arguments = json!({"left": left, "right": right});
        arguments[*key] = value.clone();
        let response = send_request(
            &mut writer,
            &mut reader,
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "tools/call",
                "params": {"name": "profiles_compare", "arguments": arguments}
            }),
        )
        .await;
        assert_eq!(response["id"], id);
        assert!(
            response.get("error").is_none(),
            "unexpected protocol error: {response}"
        );
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(
            response["result"]["structuredContent"]["kind"],
            json!("preset")
        );
        assert_eq!(
            response["result"]["structuredContent"]["message"],
            json!("invalid comparison request: only left and right preset selectors are accepted")
        );
        let raw = response.to_string();
        let sentinel = value.to_string();
        assert!(
            !raw.contains(&sentinel),
            "override value echoed back: {raw}"
        );
        assert_eq!(status_calls.load(Ordering::SeqCst), 0);
        assert_eq!(profile_calls.load(Ordering::SeqCst), 0);
    }

    let nested_override = json!({
        "left": {
            "slicer": "qidi_studio",
            "kind": "process",
            "id": "process/left",
            "root": "/tmp/nested-root"
        },
        "right": right
    });
    let response = send_request(
        &mut writer,
        &mut reader,
        json!({
            "jsonrpc": "2.0",
            "id": 40,
            "method": "tools/call",
            "params": {"name": "profiles_compare", "arguments": nested_override}
        }),
    )
    .await;
    assert_eq!(response["result"]["isError"], true);
    assert_eq!(
        response["result"]["structuredContent"]["kind"],
        json!("preset")
    );
    assert!(!response.to_string().contains("/tmp/nested-root"));
    assert_eq!(status_calls.load(Ordering::SeqCst), 0);
    assert_eq!(profile_calls.load(Ordering::SeqCst), 0);

    stop_server(writer, reader, task).await;
}
