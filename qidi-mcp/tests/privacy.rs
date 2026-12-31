//! Privacy regressions: injected sentinel keys, URL credentials and absolute
//! paths must not leak through errors, stderr or MCP tool responses.

mod support;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use qidi_mcp::model::ProfileList;
use serde_json::{Value, json};
use support::{ScriptedResponse, ScriptedServer};

const KEY_SENTINEL: &str = "sentinel-api-key-7c1f9b2e";
const URL_USER_SENTINEL: &str = "sentinel-url-user-4a8c";
const URL_PASSWORD_SENTINEL: &str = "sentinel-url-password-0d5e";
const ABSOLUTE_PATH_SENTINEL: &str = "abs-path-sentinel-2f6a";

const PROTOCOL_TIMEOUT: Duration = Duration::from_secs(5);

fn qidic() -> Command {
    Command::new(env!("CARGO_BIN_EXE_qidic"))
}

fn assert_no_sentinels(text: &str, context: &str) {
    for sentinel in [
        KEY_SENTINEL,
        URL_USER_SENTINEL,
        URL_PASSWORD_SENTINEL,
        ABSOLUTE_PATH_SENTINEL,
    ] {
        assert!(
            !text.contains(sentinel),
            "{context} leaked sentinel {sentinel:?}: {text}"
        );
    }
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "qidi-mcp-privacy-{ABSOLUTE_PATH_SENTINEL}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create privacy fixture directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write_config(&self, contents: &str) -> PathBuf {
        let path = self.path().join("qidic.toml");
        fs::write(&path, contents).expect("write privacy config");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, contents).expect("write fixture file");
}

fn write_privacy_profiles(base: &Path) -> (PathBuf, PathBuf) {
    let qidi_root = base.join("profiles/qidi-user");
    let orca_root = base.join("profiles/orca-empty");
    write_file(
        &qidi_root.join("machine/Valid Privacy Preset.json"),
        r#"{"type":"machine","name":"Valid Privacy Preset","instantiation":"true"}"#,
    );
    write_file(
        &qidi_root.join("machine/Broken Privacy Preset.json"),
        "{not json",
    );
    fs::create_dir_all(&orca_root).expect("create empty orca root");
    (qidi_root, orca_root)
}

fn privacy_config(
    printer_base_url: &str,
    api_key: Option<&str>,
    qidi_root: &Path,
    orca_root: &Path,
) -> String {
    let api_key_line = api_key
        .map(|key| format!("api_key = \"{key}\"\n"))
        .unwrap_or_default();
    format!(
        "[printer]\nbase_url = \"{printer_base_url}\"\n{api_key_line}timeout_ms = 500\n\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        qidi_root.display(),
        orca_root.display(),
    )
}

fn credential_url() -> String {
    format!("http://{URL_USER_SENTINEL}:{URL_PASSWORD_SENTINEL}@printer.invalid")
}

#[test]
fn cli_status_authentication_error_hides_sentinel_key_and_config_path() {
    let dir = TempDir::new();
    let server = ScriptedServer::start(|_| {
        ScriptedResponse::json(
            "401 Unauthorized",
            format!(r#"{{"error":{{"code":401,"message":"bad key {KEY_SENTINEL}"}}}}"#),
        )
    });
    let (qidi_root, orca_root) = write_privacy_profiles(dir.path());
    let config = dir.write_config(&privacy_config(
        &server.base_url(),
        Some(KEY_SENTINEL),
        &qidi_root,
        &orca_root,
    ));

    let output = qidic()
        .args(["status", "--config"])
        .arg(&config)
        .output()
        .expect("run qidic status with rejected key");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 status stderr");
    assert!(stderr.contains("authentication"), "stderr: {stderr}");
    assert!(
        stderr.contains("printer rejected authentication"),
        "stderr: {stderr}"
    );
    assert_no_sentinels(&stderr, "cli authentication stderr");
    assert!(!stderr.contains(&dir.path().display().to_string()));
    assert!(!stderr.contains(&config.display().to_string()));

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].header("x-api-key"), Some(KEY_SENTINEL));
    server.assert_read_only();
}

#[test]
fn cli_status_url_credentials_are_rejected_without_leaking_them() {
    let dir = TempDir::new();
    let (qidi_root, orca_root) = write_privacy_profiles(dir.path());
    let config = dir.write_config(&privacy_config(
        &credential_url(),
        Some(KEY_SENTINEL),
        &qidi_root,
        &orca_root,
    ));

    let output = qidic()
        .args(["status", "--config"])
        .arg(&config)
        .output()
        .expect("run qidic status with URL credentials");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 status stderr");
    assert!(
        stderr.contains("invalid_printer_config"),
        "stderr: {stderr}"
    );
    assert!(
        stderr.contains("must not include credentials"),
        "stderr: {stderr}"
    );
    assert_no_sentinels(&stderr, "cli URL credentials stderr");
    assert!(!stderr.contains(&dir.path().display().to_string()));
    assert!(!stderr.contains(&config.display().to_string()));
}

#[test]
fn cli_profiles_output_and_stderr_hide_absolute_roots_keys_and_credentials() {
    let dir = TempDir::new();
    let (qidi_root, orca_root) = write_privacy_profiles(dir.path());
    let config = dir.write_config(&privacy_config(
        &credential_url(),
        Some(KEY_SENTINEL),
        &qidi_root,
        &orca_root,
    ));

    let text = qidic()
        .args(["profiles", "list", "--config"])
        .arg(&config)
        .output()
        .expect("run qidic profiles list");
    assert!(text.status.success());
    let stdout = String::from_utf8(text.stdout).expect("utf-8 profiles stdout");
    let stderr = String::from_utf8(text.stderr).expect("utf-8 profiles stderr");
    assert!(
        stdout.contains("Valid Privacy Preset [machine/Valid Privacy Preset]"),
        "stdout: {stdout}"
    );
    assert!(
        stderr.contains("machine/Broken Privacy Preset"),
        "stderr: {stderr}"
    );
    assert!(
        stderr.contains("preset file is not valid JSON"),
        "stderr: {stderr}"
    );
    assert_no_sentinels(&stdout, "cli profiles text stdout");
    assert_no_sentinels(&stderr, "cli profiles text stderr");
    assert!(!stdout.contains(&qidi_root.display().to_string()));
    assert!(!stderr.contains(&qidi_root.display().to_string()));

    let json_output = qidic()
        .args(["profiles", "list", "--json", "--config"])
        .arg(&config)
        .output()
        .expect("run qidic profiles list --json");
    assert!(json_output.status.success());
    let json_stdout = String::from_utf8(json_output.stdout).expect("utf-8 profiles JSON");
    let json_stderr = String::from_utf8(json_output.stderr).expect("utf-8 profiles JSON stderr");
    let decoded: ProfileList =
        serde_json::from_str(&json_stdout).expect("decode profiles JSON output");
    assert_eq!(decoded.presets.len(), 1);
    assert_eq!(decoded.presets[0].id, "machine/Valid Privacy Preset");
    assert!(decoded.diagnostics.iter().any(|diagnostic| {
        diagnostic.id == "machine/Broken Privacy Preset"
            && diagnostic.message == "preset file is not valid JSON"
    }));
    assert_no_sentinels(&json_stdout, "cli profiles JSON stdout");
    assert_no_sentinels(&json_stderr, "cli profiles JSON stderr");
}

#[test]
fn mcp_tool_responses_and_stderr_hide_sentinels_for_success_and_invalid_printer() {
    let dir = TempDir::new();
    let (qidi_root, orca_root) = write_privacy_profiles(dir.path());
    let config = dir.write_config(&privacy_config(
        &credential_url(),
        Some(KEY_SENTINEL),
        &qidi_root,
        &orca_root,
    ));

    let mut mcp = McpClient::start(&config);

    let (profiles_response, profiles_raw) = mcp.call_tool("profiles_list");
    assert_eq!(profiles_response["result"]["isError"], false);
    let structured = &profiles_response["result"]["structuredContent"];
    assert_eq!(
        structured["presets"][0]["id"],
        "machine/Valid Privacy Preset"
    );
    assert!(structured["diagnostics"].as_array().is_some_and(|items| {
        items.iter().any(|diagnostic| {
            diagnostic["id"] == "machine/Broken Privacy Preset"
                && diagnostic["message"] == "preset file is not valid JSON"
        })
    }));
    assert_no_sentinels(&profiles_raw, "MCP profiles_list response");

    let (status_response, status_raw) = mcp.call_tool("printer_status");
    assert_eq!(status_response["result"]["isError"], true);
    assert_eq!(
        status_response["result"]["structuredContent"]["kind"],
        "invalid_printer_config"
    );
    assert_no_sentinels(&status_raw, "MCP printer_status error response");

    let stderr = mcp.stop();
    assert_no_sentinels(&stderr, "MCP serve stderr");
    assert!(!stderr.contains(&dir.path().display().to_string()));
}

#[test]
fn mcp_printer_status_authentication_and_malformed_response_hide_sentinels() {
    let cases = [
        (
            "401 Unauthorized",
            format!(r#"{{"error":{{"code":401,"message":"rejected {KEY_SENTINEL}"}}}}"#),
            "authentication",
        ),
        (
            "200 OK",
            format!(
                "{{not json {KEY_SENTINEL} {URL_USER_SENTINEL}:{URL_PASSWORD_SENTINEL} /{ABSOLUTE_PATH_SENTINEL}"
            ),
            "invalid_response",
        ),
    ];

    for (status, body, expected_kind) in cases {
        let dir = TempDir::new();
        let response_body = body.clone();
        let server =
            ScriptedServer::start(move |_| ScriptedResponse::json(status, response_body.clone()));
        let (qidi_root, orca_root) = write_privacy_profiles(dir.path());
        let config = dir.write_config(&privacy_config(
            &server.base_url(),
            Some(KEY_SENTINEL),
            &qidi_root,
            &orca_root,
        ));

        let mut mcp = McpClient::start(&config);
        let (response, raw) = mcp.call_tool("printer_status");
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(
            response["result"]["structuredContent"]["kind"],
            expected_kind
        );
        assert_no_sentinels(&raw, "MCP printer error response");
        let stderr = mcp.stop();
        assert_no_sentinels(&stderr, "MCP serve stderr");

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].header("x-api-key"), Some(KEY_SENTINEL));
        server.assert_read_only();
    }
}

#[test]
fn missing_config_absolute_path_is_hidden_in_cli_and_mcp_errors() {
    let dir = TempDir::new();
    let missing = dir.path().join("missing-abs-path-sentinel.toml");
    assert!(!missing.exists());

    for args in [
        &["status", "--config"][..],
        &["profiles", "list", "--config"][..],
    ] {
        let output = qidic()
            .args(args)
            .arg(&missing)
            .output()
            .expect("run qidic with missing config");
        assert!(!output.status.success());
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).expect("utf-8 missing config stderr");
        assert!(stderr.contains("config_read"), "stderr: {stderr}");
        assert_no_sentinels(&stderr, "CLI missing config stderr");
        assert!(!stderr.contains(&missing.display().to_string()));
    }

    let mut mcp = McpClient::start(&missing);
    for tool in ["printer_status", "profiles_list"] {
        let (response, raw) = mcp.call_tool(tool);
        assert_eq!(response["result"]["isError"], true);
        assert_eq!(
            response["result"]["structuredContent"]["kind"],
            "config_read"
        );
        assert_no_sentinels(&raw, "MCP missing config tool response");
        assert!(!raw.contains(&missing.display().to_string()));
    }
    let stderr = mcp.stop();
    assert_no_sentinels(&stderr, "MCP missing config stderr");
    assert!(!stderr.contains(&missing.display().to_string()));
}

struct McpClient {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<String, String>>,
    stderr: Option<JoinHandle<String>>,
    next_id: u64,
}

impl McpClient {
    fn start(config: &Path) -> Self {
        let mut child = qidic()
            .args(["serve", "--config"])
            .arg(config)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn qidic serve");
        let stdin = child.stdin.take().expect("MCP stdin");
        let stdout = child.stdout.take().expect("MCP stdout");
        let stderr = child.stderr.take().expect("MCP stderr");

        let stderr_handle = thread::spawn(move || {
            let mut text = String::new();
            let mut reader = BufReader::new(stderr);
            let _ = reader.read_to_string(&mut text);
            text
        });

        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => {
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
            stderr: Some(stderr_handle),
            next_id: 1,
        };

        let (initialize, _) = client.request(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "qidi-mcp-privacy-test", "version": "0.1.0"}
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

    fn request(&mut self, message: Value) -> (Value, String) {
        let expected_id = message["id"].clone();
        self.send(message);
        let deadline = Instant::now() + PROTOCOL_TIMEOUT;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or(Duration::ZERO);
            match self.lines.recv_timeout(remaining) {
                Ok(Ok(line)) => {
                    let value: Value = serde_json::from_str(line.trim_end())
                        .unwrap_or_else(|error| panic!("non-protocol MCP line {line:?}: {error}"));
                    if value.get("id") == Some(&expected_id) {
                        return (value, line);
                    }
                }
                Ok(Err(error)) => panic!("read MCP stdout: {error}"),
                Err(RecvTimeoutError::Timeout) => {
                    panic!("timed out waiting for MCP response id {expected_id}")
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("MCP server closed before responding to id {expected_id}")
                }
            }
        }
    }

    fn call_tool(&mut self, name: &str) -> (Value, String) {
        let id = self.next_id;
        self.next_id += 1;
        let (response, raw) = self.request(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": {}}
        }));
        assert!(
            response.get("error").is_none(),
            "unexpected MCP error: {response}"
        );
        (response, raw)
    }

    fn stop(mut self) -> String {
        drop(self.stdin.take());
        let deadline = Instant::now() + PROTOCOL_TIMEOUT;
        loop {
            if let Some(status) = self
                .child
                .as_mut()
                .expect("MCP child running")
                .try_wait()
                .expect("poll MCP server")
            {
                assert!(status.success(), "MCP server exited with {status:?}");
                self.child.take();
                break;
            }
            assert!(
                Instant::now() < deadline,
                "MCP server did not exit after stdin closed"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let stderr = self
            .stderr
            .take()
            .expect("stderr handle")
            .join()
            .expect("join stderr reader");
        assert!(
            stderr.contains("serving MCP over stdio"),
            "expected startup diagnostic on stderr: {stderr:?}"
        );
        stderr
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
    }
}
