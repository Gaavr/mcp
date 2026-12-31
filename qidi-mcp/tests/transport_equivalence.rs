//! Compare decoded CLI JSON with MCP tool results over the same fixtures.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use qidi_mcp::model::{PrinterStatus, ProfileList};
use serde_json::{Value, json};
use support::{KlipperState, MockServer, TempConfig};

const TIMEOUT_MS: u64 = 2_000;
const PROTOCOL_TIMEOUT: Duration = Duration::from_secs(5);

fn qidic() -> Command {
    Command::new(env!("CARGO_BIN_EXE_qidic"))
}

fn printer_config(server: &MockServer) -> TempConfig {
    TempConfig::new(&format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = {TIMEOUT_MS}\n",
        server.base_url()
    ))
}

fn cli_json(args: &[&str], config: &TempConfig) -> Value {
    let output = qidic()
        .args(args)
        .arg("--config")
        .arg(config.path())
        .output()
        .expect("run qidic CLI");
    assert!(
        output.status.success(),
        "CLI failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "unexpected CLI stderr");
    serde_json::from_slice(&output.stdout).expect("CLI JSON output")
}

struct McpClient {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<String, String>>,
    next_id: u64,
}

impl McpClient {
    fn start(config: &TempConfig) -> Self {
        let mut child = qidic()
            .args(["serve", "--config"])
            .arg(config.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn qidic serve");
        let stdin = child.stdin.take().expect("MCP stdin");
        let stdout: ChildStdout = child.stdout.take().expect("MCP stdout");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if sender.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(Err(error.to_string()));
                        break;
                    }
                }
            }
        });
        let mut client = Self {
            child: Some(child),
            stdin: Some(stdin),
            lines: receiver,
            next_id: 1,
        };

        let initialize = client.request(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "qidi-mcp-equivalence-test", "version": "0.1.0"}
            }
        }));
        assert_eq!(initialize["id"], 1);
        assert_eq!(initialize["result"]["protocolVersion"], "2025-11-25");
        client.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client.next_id = 2;
        client
    }

    fn send(&mut self, message: Value) {
        let stdin = self.stdin.as_mut().expect("MCP stdin open");
        writeln!(stdin, "{message}").expect("write MCP message");
        stdin.flush().expect("flush MCP message");
    }

    fn request(&mut self, message: Value) -> Value {
        let expected_id = message["id"].clone();
        self.send(message);
        let deadline = Instant::now() + PROTOCOL_TIMEOUT;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or(Duration::ZERO);
            let line = match self.lines.recv_timeout(remaining) {
                Ok(Ok(line)) => line,
                Ok(Err(error)) => panic!("read MCP line: {error}"),
                Err(RecvTimeoutError::Timeout) => {
                    panic!("timed out waiting for MCP response id {expected_id}")
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("MCP server closed before responding to id {expected_id}")
                }
            };
            let response: Value = serde_json::from_str(line.trim_end()).expect("MCP protocol JSON");
            assert_eq!(response["jsonrpc"], "2.0");
            if response.get("id") == Some(&expected_id) {
                return response;
            }
        }
    }

    fn call_tool(&mut self, name: &str) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let response = self.request(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": {}}
        }));
        assert!(
            response.get("error").is_none(),
            "unexpected MCP error: {response}"
        );
        let result = response["result"]
            .as_object()
            .expect("MCP tool result object");
        assert_eq!(result["isError"], false, "MCP tool failed: {response}");

        let structured = result["structuredContent"].clone();
        let content = result["content"].as_array().expect("MCP content array");
        assert_eq!(content.len(), 1);
        let text = content[0]["text"].as_str().expect("MCP text content");
        let decoded_text: Value = serde_json::from_str(text).expect("MCP text JSON");
        assert_eq!(decoded_text, structured);
        structured
    }

    fn stop(mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + PROTOCOL_TIMEOUT;
        loop {
            let status = self
                .child
                .as_mut()
                .expect("MCP child running")
                .try_wait()
                .expect("poll MCP server");
            if let Some(status) = status {
                assert!(status.success(), "MCP server exited with {status:?}");
                self.child.take();
                return;
            }
            assert!(
                Instant::now() < deadline,
                "MCP server did not exit after stdin closed"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
fn cli_status_json_matches_mcp_printer_status_for_fixed_clock_fixtures() {
    for state in [
        KlipperState::Ready,
        KlipperState::Starting,
        KlipperState::Disconnected,
    ] {
        let server = MockServer::start(state);
        let config = printer_config(&server);

        let cli_value = cli_json(&["status", "--json"], &config);
        let cli_requests: Vec<(String, String)> = server
            .requests()
            .into_iter()
            .map(|request| (request.method, request.path))
            .collect();
        assert!(!cli_requests.is_empty());
        server.clear_requests();

        let mut mcp = McpClient::start(&config);
        let mcp_value = mcp.call_tool("printer_status");
        mcp.stop();

        let mcp_requests: Vec<(String, String)> = server
            .requests()
            .into_iter()
            .map(|request| (request.method, request.path))
            .collect();
        assert_eq!(mcp_requests, cli_requests);
        server.assert_read_only();

        let cli_status: PrinterStatus =
            serde_json::from_value(cli_value.clone()).expect("decode CLI status");
        let mcp_status: PrinterStatus =
            serde_json::from_value(mcp_value.clone()).expect("decode MCP status");
        assert_eq!(mcp_value, cli_value, "state {state:?}");
        assert_eq!(mcp_status, cli_status, "state {state:?}");
    }
}

struct FixtureDir {
    path: PathBuf,
}

impl FixtureDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "qidi-mcp-equivalence-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create fixture directory");
        Self { path }
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture parent");
    }
    fs::write(path, value.to_string()).expect("write fixture");
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read fixture directory")
            .flatten()
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                visit(base, &path, out);
            } else {
                let relative = path
                    .strip_prefix(base)
                    .expect("fixture path under root")
                    .to_path_buf();
                out.insert(relative, fs::read(&path).expect("read fixture"));
            }
        }
    }

    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

#[test]
fn cli_profiles_json_matches_mcp_profiles_list_for_fixed_fixtures() {
    let dir = FixtureDir::new("profiles");
    let qidi_root = dir.path.join("qidi-user");
    let orca_root = dir.path.join("orca-user");

    write_json(
        &qidi_root.join("machine/Shared Profile.json"),
        &json!({"type": "machine", "name": "Shared Profile", "instantiation": "true"}),
    );
    write_json(
        &qidi_root.join("machine/Valid.json"),
        &json!({"type": "machine", "name": "Valid"}),
    );
    write_json(
        &qidi_root.join("machine/Cycle A.json"),
        &json!({"type": "machine", "name": "Cycle A", "inherits": "Cycle B"}),
    );
    write_json(
        &qidi_root.join("machine/Cycle B.json"),
        &json!({"type": "machine", "name": "Cycle B", "inherits": "Cycle A"}),
    );
    write_json(
        &orca_root.join("machine/Shared Profile.json"),
        &json!({"type": "machine", "name": "Shared Profile", "instantiation": "true"}),
    );

    let before = snapshot_tree(&dir.path);
    let server = MockServer::start(KlipperState::Ready);
    let config = TempConfig::new(&format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = {TIMEOUT_MS}\n\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        server.base_url(),
        qidi_root.display(),
        orca_root.display(),
    ));

    let cli_value = cli_json(&["profiles", "list", "--json"], &config);
    let mut mcp = McpClient::start(&config);
    let mcp_value = mcp.call_tool("profiles_list");
    mcp.stop();

    let cli_profiles: ProfileList =
        serde_json::from_value(cli_value.clone()).expect("decode CLI profiles");
    let mcp_profiles: ProfileList =
        serde_json::from_value(mcp_value.clone()).expect("decode MCP profiles");
    assert_eq!(mcp_value, cli_value);
    assert_eq!(mcp_profiles, cli_profiles);

    let shared: Vec<_> = cli_profiles
        .presets
        .iter()
        .filter(|preset| preset.name == "Shared Profile")
        .collect();
    assert_eq!(shared.len(), 2);
    assert!(
        !cli_profiles
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains(&dir.path.display().to_string()))
    );
    assert!(!cli_profiles.presets.is_empty());
    assert!(server.requests().is_empty());
    assert_eq!(snapshot_tree(&dir.path), before);
}
