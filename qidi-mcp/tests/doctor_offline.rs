//! Process-boundary offline and privacy tests for `qidic doctor`.
//!
//! Every test spawns the real `qidic` binary with an isolated synthetic
//! environment: synthetic `HOME`, `XDG_CONFIG_HOME`, working directory and
//! configuration path, sentinel executable shims prepended to `PATH` for
//! slicer and printer tools, and a local recording listener used as
//! `base_url`. No real profiles, printer or network target are used.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{TempDir, assert_no_side_effects};

const PATH_SENTINEL: &str = "sentinel-doctor-path-6f2b91";
const HOME_SENTINEL: &str = "sentinel-doctor-home-8a4d17";
const XDG_SENTINEL: &str = "sentinel-doctor-xdg-2c9e53";
const API_KEY_SENTINEL: &str = "sentinel-doctor-api-key-5d7f04";
const ROOT_QIDI_SENTINEL: &str = "sentinel-doctor-qidi-root-e31b68";
const ROOT_ORCA_SENTINEL: &str = "sentinel-doctor-orca-root-4f92c0";
const RAW_TOML_SENTINEL: &str = "sentinel-doctor-raw-toml-b7c315";
const URL_PATH_SENTINEL: &str = "sentinel-doctor-base-url-9e0a72";
const SHIM_MARKER_NAME: &str = "sentinel-shim-invoked.marker";

const SLICER_SHIMS: [&str; 8] = [
    "QIDIStudio",
    "qidi-studio",
    "qidi_studio",
    "OrcaSlicer",
    "orca-slicer",
    "orca_slicer",
    "qidi-studio-cli",
    "orca-slicer-cli",
];

const PRINTER_SHIMS: [&str; 6] = [
    "moonraker",
    "klipper",
    "klippy",
    "qidi-printer",
    "qidi_printer",
    "printer-cli",
];

const PROTOCOL_TIMEOUT: Duration = Duration::from_secs(5);

type Snapshot = BTreeMap<PathBuf, Option<Vec<u8>>>;

struct RecordingListener {
    addr: SocketAddr,
    accepted: Arc<AtomicUsize>,
    received_bytes: Arc<AtomicUsize>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RecordingListener {
    fn start() -> Self {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind recording listener");
        listener
            .set_nonblocking(true)
            .expect("set recording listener nonblocking");
        let addr = listener.local_addr().expect("recording listener address");
        let accepted = Arc::new(AtomicUsize::new(0));
        let received_bytes = Arc::new(AtomicUsize::new(0));
        let shutdown = Arc::new(AtomicBool::new(false));

        let thread_accepted = Arc::clone(&accepted);
        let thread_bytes = Arc::clone(&received_bytes);
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _peer)) => {
                        thread_accepted.fetch_add(1, Ordering::SeqCst);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                        let mut buffer = [0_u8; 512];
                        loop {
                            match stream.read(&mut buffer) {
                                Ok(0) => break,
                                Ok(read) => {
                                    thread_bytes.fetch_add(read, Ordering::SeqCst);
                                }
                                Err(error)
                                    if matches!(
                                        error.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::TimedOut
                                    ) =>
                                {
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            accepted,
            received_bytes,
            shutdown,
            handle: Some(handle),
        }
    }

    fn addr(&self) -> SocketAddr {
        self.addr
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }

    fn violation(&self) -> Option<String> {
        let accepted = self.accepted();
        if accepted != 0 {
            return Some(format!(
                "recording listener accepted {accepted} TCP connection(s)"
            ));
        }
        let received_bytes = self.received_bytes.load(Ordering::SeqCst);
        if received_bytes != 0 {
            return Some(format!(
                "recording listener received {received_bytes} byte(s)"
            ));
        }
        None
    }

    fn assert_silent(&self, context: &str) {
        assert_no_side_effects(context, || self.violation());
        assert_eq!(
            self.accepted(),
            0,
            "{context}: recording listener must accept zero connections"
        );
    }
}

impl Drop for RecordingListener {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn install_shims(shim_dir: &Path, marker_path: &Path) {
    fs::create_dir_all(shim_dir).expect("create sentinel shim directory");
    let marker = shell_single_quote(&marker_path.to_string_lossy());
    let script = format!("#!/bin/sh\nprintf '%s\\n' \"$0\" >> {marker}\nexit 97\n");
    for name in SLICER_SHIMS.into_iter().chain(PRINTER_SHIMS) {
        let path = shim_dir.join(name);
        fs::write(&path, &script).expect("write sentinel shim");
        let mut permissions = fs::metadata(&path)
            .expect("read sentinel shim metadata")
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).expect("mark sentinel shim executable");
    }
}

fn collect_snapshot(root: &Path, dir: &Path, snapshot: &mut Snapshot) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read snapshot directory")
        .map(|entry| entry.expect("snapshot directory entry").path())
        .collect();
    entries.sort();
    for entry in entries {
        let relative = entry
            .strip_prefix(root)
            .expect("snapshot entry is inside root")
            .to_path_buf();
        if entry.is_dir() {
            snapshot.insert(relative, None);
            collect_snapshot(root, &entry, snapshot);
        } else {
            let bytes = fs::read(&entry).expect("read snapshot file");
            snapshot.insert(relative, Some(bytes));
        }
    }
}

fn snapshot_tree(root: &Path) -> Snapshot {
    let mut snapshot = Snapshot::new();
    collect_snapshot(root, root, &mut snapshot);
    snapshot
}

struct SyntheticEnvironment {
    temp: TempDir,
    home: PathBuf,
    xdg_config_home: PathBuf,
    workdir: PathBuf,
    config_dir: PathBuf,
    qidi_root: PathBuf,
    orca_root: PathBuf,
    shim_dir: PathBuf,
    marker_dir: PathBuf,
    marker_path: PathBuf,
    listener: RecordingListener,
    base_url: String,
}

impl SyntheticEnvironment {
    fn new(label: &str) -> Self {
        let temp = TempDir::new("doctor-offline", &format!("{label}-{PATH_SENTINEL}"));
        let home = temp.path().join(format!("home-{HOME_SENTINEL}"));
        let xdg_config_home = temp.path().join(format!("xdg-{XDG_SENTINEL}"));
        let workdir = temp.path().join(format!("work-{PATH_SENTINEL}"));
        let config_dir = temp.path().join(format!("config-{PATH_SENTINEL}"));
        let qidi_root = temp.path().join(format!("qidi-root-{ROOT_QIDI_SENTINEL}"));
        let orca_root = temp.path().join(format!("orca-root-{ROOT_ORCA_SENTINEL}"));
        let shim_dir = temp.path().join("sentinel-shims");
        let marker_dir = temp.path().join("sentinel-markers");
        let marker_path = marker_dir.join(SHIM_MARKER_NAME);

        for dir in [
            &home,
            &xdg_config_home,
            &workdir,
            &config_dir,
            &qidi_root,
            &orca_root,
            &shim_dir,
            &marker_dir,
        ] {
            fs::create_dir_all(dir).expect("create synthetic directory");
        }
        fs::write(
            qidi_root.join("profile-marker.json"),
            format!("{{\"sentinel\":\"{RAW_TOML_SENTINEL}\"}}"),
        )
        .expect("write synthetic qidi profile marker");
        fs::write(
            orca_root.join("profile-marker.json"),
            format!("{{\"sentinel\":\"{RAW_TOML_SENTINEL}\"}}"),
        )
        .expect("write synthetic orca profile marker");
        install_shims(&shim_dir, &marker_path);

        let listener = RecordingListener::start();
        let base_url = format!("{}/{URL_PATH_SENTINEL}", listener.url());

        Self {
            temp,
            home,
            xdg_config_home,
            workdir,
            config_dir,
            qidi_root,
            orca_root,
            shim_dir,
            marker_dir,
            marker_path,
            listener,
            base_url,
        }
    }

    fn write_config(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.config_dir.join(name);
        fs::write(&path, contents).expect("write synthetic configuration");
        path
    }

    fn config_contents(&self, printer: &str, profiles: Option<&str>) -> String {
        let mut contents = format!("# {RAW_TOML_SENTINEL}\n{printer}\n");
        if let Some(profiles) = profiles {
            contents.push_str(profiles);
            contents.push('\n');
        }
        contents
    }

    fn valid_contents(&self) -> String {
        self.config_contents(
            &format!(
                "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\n",
                self.base_url
            ),
            Some(&format!(
                "[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
                self.qidi_root.display(),
                self.orca_root.display()
            )),
        )
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_qidic"));
        command.args(args);
        command.env_clear();
        command.current_dir(&self.workdir);
        command.env("HOME", &self.home);
        command.env("XDG_CONFIG_HOME", &self.xdg_config_home);
        command.env("PATH", format!("{}:/usr/bin:/bin", self.shim_dir.display()));
        command
    }

    fn snapshot(&self) -> Snapshot {
        snapshot_tree(self.temp.path())
    }

    fn forbidden(&self, extra: &[&Path]) -> Vec<String> {
        let mut tokens = vec![
            PATH_SENTINEL.to_string(),
            HOME_SENTINEL.to_string(),
            XDG_SENTINEL.to_string(),
            API_KEY_SENTINEL.to_string(),
            ROOT_QIDI_SENTINEL.to_string(),
            ROOT_ORCA_SENTINEL.to_string(),
            RAW_TOML_SENTINEL.to_string(),
            URL_PATH_SENTINEL.to_string(),
            self.temp.path().display().to_string(),
            self.home.display().to_string(),
            self.xdg_config_home.display().to_string(),
            self.workdir.display().to_string(),
            self.config_dir.display().to_string(),
            self.qidi_root.display().to_string(),
            self.orca_root.display().to_string(),
            self.base_url.clone(),
            self.listener.url(),
            self.listener.addr().to_string(),
        ];
        for path in extra {
            tokens.push(path.display().to_string());
        }
        tokens
    }

    fn assert_no_marker_files(&self, context: &str) {
        assert!(
            !self.marker_path.exists(),
            "{context}: sentinel shim marker must not exist"
        );
        let entries = fs::read_dir(&self.marker_dir)
            .expect("read sentinel marker directory")
            .count();
        assert_eq!(
            entries, 0,
            "{context}: sentinel marker directory must remain empty"
        );
    }

    fn assert_clean_after(
        &self,
        before: &Snapshot,
        output: &Output,
        context: &str,
        extra: &[&Path],
    ) {
        self.assert_no_marker_files(context);
        self.listener.assert_silent(context);
        let after = self.snapshot();
        assert_eq!(
            before, &after,
            "{context}: synthetic configuration and roots must remain unchanged"
        );

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        for token in self.forbidden(extra) {
            assert!(
                !stdout.contains(token.as_str()),
                "{context}: stdout leaked forbidden token {token:?}: {stdout:?}"
            );
            assert!(
                !stderr.contains(token.as_str()),
                "{context}: stderr leaked forbidden token {token:?}: {stderr:?}"
            );
        }
    }
}

fn stdout_string(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("utf-8 stdout")
}

fn stderr_string(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("utf-8 stderr")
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
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn child_doctor_valid_configuration_is_offline_private_and_read_only() {
    let env = SyntheticEnvironment::new("valid");
    let config_path = env.write_config("config-valid.toml", &env.valid_contents());
    let before = env.snapshot();

    let text = env
        .command(&["doctor", "--config"])
        .arg(&config_path)
        .output()
        .expect("run qidic doctor text");
    assert_eq!(text.status.code(), Some(0));
    assert_eq!(
        stdout_string(&text),
        "Status: ok\nPrinter: ok\nProfiles: ok\n"
    );
    assert!(text.stderr.is_empty());
    env.assert_clean_after(&before, &text, "valid text doctor", &[&config_path]);

    let json_output = env
        .command(&["doctor", "--config"])
        .arg(&config_path)
        .args(["--json"])
        .output()
        .expect("run qidic doctor json");
    assert_eq!(json_output.status.code(), Some(0));
    assert!(json_output.stderr.is_empty());
    let value: Value =
        serde_json::from_str(&stdout_string(&json_output)).expect("doctor JSON report");
    assert_eq!(
        value,
        json!({
            "status": "ok",
            "sections": {
                "printer": {
                    "status": "ok",
                    "error_kind": null,
                    "message": null
                },
                "profiles": {
                    "status": "ok",
                    "error_kind": null,
                    "message": null
                }
            }
        })
    );
    env.assert_clean_after(&before, &json_output, "valid json doctor", &[&config_path]);
}

#[test]
fn child_doctor_failures_are_private_and_have_no_side_effects() {
    let env = SyntheticEnvironment::new("failures");
    let invalid_printer = env.write_config(
        "fail-invalid-printer.toml",
        &env.config_contents(
            &format!(
                "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\nunknown_field = \"{RAW_TOML_SENTINEL}\"\n",
                env.base_url
            ),
            Some(&format!(
                "[profiles]\nqidi_studio_roots = [\"{}\"]\n",
                env.qidi_root.display()
            )),
        ),
    );
    let invalid_profiles = env.write_config(
        "fail-invalid-profiles.toml",
        &env.config_contents(
            &format!(
                "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\n",
                env.base_url
            ),
            Some(&format!(
                "[profiles]\nqidi_studio_roots = [\"relative/{ROOT_QIDI_SENTINEL}\"]\n"
            )),
        ),
    );
    let malformed = env.write_config(
        "fail-malformed.toml",
        &format!(
            "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\n# {RAW_TOML_SENTINEL}\n",
            env.base_url
        ),
    );
    let missing = env.config_dir.join("fail-missing-sentinel.toml");
    assert!(!missing.exists());
    let before = env.snapshot();

    let cases = [
        (
            "invalid-printer",
            &invalid_printer,
            "Status: error\nPrinter: error [invalid_printer_config]: printer configuration has invalid or unknown fields\nProfiles: ok\n",
        ),
        (
            "invalid-profiles",
            &invalid_profiles,
            "Status: error\nPrinter: ok\nProfiles: error [invalid_profile_config]: profiles.qidi_studio_roots entries must be non-empty absolute paths\n",
        ),
        (
            "malformed",
            &malformed,
            "Status: error\nPrinter: error [config_read]: configuration file is not valid TOML\nProfiles: error [config_read]: configuration file is not valid TOML\n",
        ),
        (
            "missing",
            &missing,
            "Status: error\nPrinter: error [config_read]: could not read configuration file\nProfiles: error [config_read]: could not read configuration file\n",
        ),
    ];

    for (label, path, expected_text) in cases {
        for args in [vec!["--format", "text"], vec!["--json"]] {
            let output = env
                .command(&["doctor", "--config"])
                .arg(path)
                .args(&args)
                .output()
                .expect("run failing qidic doctor");
            assert_eq!(output.status.code(), Some(1), "{label} {args:?} exit");
            assert!(
                output.stderr.is_empty(),
                "{label} {args:?} stderr: {}",
                stderr_string(&output)
            );
            let stdout = stdout_string(&output);
            if args == ["--format", "text"] {
                assert_eq!(stdout, expected_text, "{label} text output");
            } else {
                let value: Value = serde_json::from_str(&stdout)
                    .unwrap_or_else(|error| panic!("{label} JSON report: {error}"));
                assert_eq!(value["status"], json!("error"), "{label} JSON status");
                assert!(
                    !stdout.contains("doctor"),
                    "{label} JSON report unexpectedly mentions doctor: {stdout}"
                );
            }
            env.assert_clean_after(
                &before,
                &output,
                &format!("{label} {args:?} doctor"),
                &[path, &missing],
            );
        }
    }
}

#[test]
fn child_doctor_resolves_config_path_through_all_synthetic_traces() {
    let env = SyntheticEnvironment::new("resolution");

    let default_config = env.workdir.join("qidic.toml");
    fs::write(&default_config, env.valid_contents()).expect("write default synthetic config");
    let env_config = env.write_config(
        "env-config.toml",
        &env.config_contents(
            &format!(
                "[printer]\nbase_url = \"ftp://{URL_PATH_SENTINEL}\"\napi_key = \"{API_KEY_SENTINEL}\"\n"
            ),
            Some(&format!(
                "[profiles]\nqidi_studio_roots = [\"{}\"]\n",
                env.qidi_root.display()
            )),
        ),
    );
    let explicit_config = env.write_config(
        "explicit-config.toml",
        &env.config_contents(
            &format!(
                "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\n",
                env.base_url
            ),
            Some(&format!(
                "[profiles]\nqidi_studio_roots = [\"relative/{ROOT_QIDI_SENTINEL}\"]\n"
            )),
        ),
    );
    let before = env.snapshot();
    let all_paths: [&Path; 3] = [
        default_config.as_path(),
        env_config.as_path(),
        explicit_config.as_path(),
    ];

    // No flag and no environment variable: ./qidic.toml from the working
    // directory.
    let by_default = env
        .command(&["doctor"])
        .output()
        .expect("run default resolution doctor");
    assert_eq!(by_default.status.code(), Some(0));
    assert_eq!(
        stdout_string(&by_default),
        "Status: ok\nPrinter: ok\nProfiles: ok\n"
    );
    assert!(by_default.stderr.is_empty());
    env.assert_clean_after(
        &before,
        &by_default,
        "default ./qidic.toml resolution",
        &all_paths,
    );

    // Non-empty QIDIC_CONFIG overrides ./qidic.toml.
    let by_env = env
        .command(&["doctor"])
        .env("QIDIC_CONFIG", &env_config)
        .output()
        .expect("run env resolution doctor");
    assert_eq!(by_env.status.code(), Some(1));
    assert_eq!(
        stdout_string(&by_env),
        "Status: error\nPrinter: error [invalid_printer_config]: printer.base_url must use http or https\nProfiles: ok\n"
    );
    assert!(by_env.stderr.is_empty());
    env.assert_clean_after(&before, &by_env, "QIDIC_CONFIG resolution", &all_paths);

    // Empty QIDIC_CONFIG falls back to ./qidic.toml.
    let by_empty_env = env
        .command(&["doctor"])
        .env("QIDIC_CONFIG", "")
        .output()
        .expect("run empty env resolution doctor");
    assert_eq!(by_empty_env.status.code(), Some(0));
    assert_eq!(
        stdout_string(&by_empty_env),
        "Status: ok\nPrinter: ok\nProfiles: ok\n"
    );
    assert!(by_empty_env.stderr.is_empty());
    env.assert_clean_after(
        &before,
        &by_empty_env,
        "empty QIDIC_CONFIG resolution",
        &all_paths,
    );

    // --config overrides both QIDIC_CONFIG and ./qidic.toml.
    let by_flag = env
        .command(&["doctor", "--config"])
        .arg(&explicit_config)
        .env("QIDIC_CONFIG", &env_config)
        .output()
        .expect("run --config resolution doctor");
    assert_eq!(by_flag.status.code(), Some(1));
    assert_eq!(
        stdout_string(&by_flag),
        "Status: error\nPrinter: ok\nProfiles: error [invalid_profile_config]: profiles.qidi_studio_roots entries must be non-empty absolute paths\n"
    );
    assert!(by_flag.stderr.is_empty());
    env.assert_clean_after(&before, &by_flag, "--config resolution", &all_paths);
}

#[test]
fn child_mcp_tool_discovery_is_unchanged_and_exposes_no_doctor_tool() {
    let env = SyntheticEnvironment::new("mcp");
    let config_path = env.write_config("mcp-config.toml", &env.valid_contents());
    let before = env.snapshot();

    let mut child = env
        .command(&["serve", "--config"])
        .arg(&config_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn qidic serve");
    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let stderr = child.stderr.take().expect("child stderr");
    let mut reader = BufReader::new(stdout);

    let requests = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "qidi-mcp-doctor-offline-test", "version": "0.1.0"}
            }
        }),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
    ];
    for request in &requests {
        writeln!(stdin, "{request}").expect("write MCP request");
    }
    stdin.flush().expect("flush MCP requests");

    let mut initialize_line = String::new();
    reader
        .read_line(&mut initialize_line)
        .expect("read initialize response");
    let initialize: Value =
        serde_json::from_str(initialize_line.trim_end()).expect("initialize response JSON");
    assert_eq!(initialize["id"], 1);
    assert_eq!(initialize["result"]["protocolVersion"], "2025-11-25");

    let mut tools_line = String::new();
    reader
        .read_line(&mut tools_line)
        .expect("read tools/list response");
    let tools: Value =
        serde_json::from_str(tools_line.trim_end()).expect("tools/list response JSON");
    assert_eq!(tools["id"], 2);
    assert_eq!(
        tools["result"],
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
    let tool_names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert_eq!(
        tool_names,
        [
            "printer_status",
            "box_status",
            "profiles_list",
            "profiles_compare"
        ]
    );
    assert!(!tool_names.contains(&"doctor"));

    drop(stdin);
    let status = wait_for_exit(child, PROTOCOL_TIMEOUT);
    assert!(status.success(), "qidic serve exited with {status:?}");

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
        .expect("read serve stderr");
    assert!(
        stderr_text.contains("serving MCP over stdio"),
        "expected serve startup diagnostic: {stderr_text:?}"
    );
    for token in env.forbidden(&[&config_path]) {
        assert!(
            !initialize_line.contains(token.as_str()),
            "MCP initialize response leaked forbidden token {token:?}"
        );
        assert!(
            !tools_line.contains(token.as_str()),
            "MCP tools/list response leaked forbidden token {token:?}"
        );
        assert!(
            !stderr_text.contains(token.as_str()),
            "MCP stderr leaked forbidden token {token:?}"
        );
    }
    env.assert_no_marker_files("MCP tool discovery");
    env.listener.assert_silent("MCP tool discovery");
    assert_eq!(
        before,
        env.snapshot(),
        "MCP tool discovery: synthetic configuration and roots must remain unchanged"
    );
}
