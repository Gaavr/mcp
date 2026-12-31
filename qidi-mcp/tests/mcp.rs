use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use qidi_mcp::mcp::serve_with;
use qidi_mcp::model::{Error, PrinterStatus, ProfileList, Readiness};
use qidi_mcp::services::{PrinterStatusService, ProfileListService, Services};
use serde_json::{Value, json};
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
    assert!(result["capabilities"].is_object());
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
