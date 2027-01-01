//! CLI and MCP offline profile comparison equivalence tests.
//!
//! Each interface copies the checked-in shared fixture set unchanged into its
//! own temporary directory under its own test-owned temporary root and copies
//! the checked-in configuration template into its own temporary configuration
//! location, rewriting only its root path fields to point at its own temporary
//! fixture copy. CLI and MCP child processes run with a synthetic `HOME` and
//! `XDG_CONFIG_HOME` inside those temporary roots.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use qidi_mcp::config::ConfigFile;
use qidi_mcp::model::{ComparisonResult, PresetKind, PresetOrigin, Slicer};
use serde_json::{Value, json};
use support::TempDir;

const SENTINEL_TOKENS: [&str; 3] = [
    "SENTINEL_",
    "sentinel-config-printer",
    "/qidi-sentinel-absolute-root",
];

const ROOT_NAMES: [&str; 4] = ["qidi-bundled", "qidi-user", "orca-bundled", "orca-user"];

const ROOT_MARKERS: [(&str, &str); 4] = [
    (
        "/qidi-sentinel-absolute-root/template/qidi-bundled",
        "qidi-bundled",
    ),
    (
        "/qidi-sentinel-absolute-root/template/qidi-user",
        "qidi-user",
    ),
    (
        "/qidi-sentinel-absolute-root/template/orca-bundled",
        "orca-bundled",
    ),
    (
        "/qidi-sentinel-absolute-root/template/orca-user",
        "orca-user",
    ),
];

const PROCESS_TIMEOUT: Duration = Duration::from_secs(10);
const PROTOCOL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq)]
enum SnapshotEntry {
    Directory,
    File(Vec<u8>),
    Symlink(PathBuf),
}

fn checked_in_fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("offline-profile-comparison")
}

fn collect_snapshot(root: &Path, directory: &Path, entries: &mut BTreeMap<PathBuf, SnapshotEntry>) {
    let mut children: Vec<_> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read fixture directory {}: {error}", directory.display()))
        .map(|entry| entry.expect("read fixture entry"))
        .collect();
    children.sort_by_key(|entry| entry.file_name());

    for child in children {
        let path = child.path();
        let relative = path
            .strip_prefix(root)
            .expect("fixture entry must be under the snapshot root")
            .to_path_buf();
        let metadata = fs::symlink_metadata(&path)
            .unwrap_or_else(|error| panic!("read fixture metadata {}: {error}", path.display()));
        let file_type = metadata.file_type();
        if file_type.is_dir() {
            entries.insert(relative, SnapshotEntry::Directory);
            collect_snapshot(root, &path, entries);
        } else if file_type.is_file() {
            let bytes = fs::read(&path)
                .unwrap_or_else(|error| panic!("read fixture file {}: {error}", path.display()));
            entries.insert(relative, SnapshotEntry::File(bytes));
        } else if file_type.is_symlink() {
            let target = fs::read_link(&path)
                .unwrap_or_else(|error| panic!("read fixture symlink {}: {error}", path.display()));
            entries.insert(relative, SnapshotEntry::Symlink(target));
        } else {
            panic!("unsupported fixture entry type at {}", path.display());
        }
    }
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, SnapshotEntry> {
    let mut entries = BTreeMap::new();
    collect_snapshot(root, root, &mut entries);
    entries
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination)
        .unwrap_or_else(|error| panic!("create fixture copy {}: {error}", destination.display()));
    let mut children: Vec<_> = fs::read_dir(source)
        .unwrap_or_else(|error| panic!("read fixture source {}: {error}", source.display()))
        .map(|entry| entry.expect("read fixture source entry"))
        .collect();
    children.sort_by_key(|entry| entry.file_name());

    for child in children {
        let path = child.path();
        let target = destination.join(child.file_name());
        let metadata = fs::symlink_metadata(&path).unwrap_or_else(|error| {
            panic!("read fixture source metadata {}: {error}", path.display())
        });
        let file_type = metadata.file_type();
        if file_type.is_dir() {
            copy_tree(&path, &target);
        } else if file_type.is_file() {
            fs::copy(&path, &target).unwrap_or_else(|error| {
                panic!(
                    "copy fixture file {} to {}: {error}",
                    path.display(),
                    target.display()
                )
            });
        } else if file_type.is_symlink() {
            let link_target = fs::read_link(&path)
                .unwrap_or_else(|error| panic!("read fixture symlink {}: {error}", path.display()));
            symlink(link_target, &target).unwrap_or_else(|error| {
                panic!("create fixture symlink {}: {error}", target.display())
            });
        } else {
            panic!("unsupported fixture entry type at {}", path.display());
        }
    }
}

struct SharedFixtureCopy {
    temp: TempDir,
    checked_in: PathBuf,
    fixture_root: PathBuf,
    config_path: PathBuf,
    home: PathBuf,
    xdg_config_home: PathBuf,
}

impl SharedFixtureCopy {
    fn new(label: &str) -> Self {
        let checked_in = checked_in_fixture_dir();
        assert!(
            checked_in.is_absolute() && checked_in.is_dir(),
            "checked-in fixture directory must exist: {}",
            checked_in.display()
        );

        let temp = TempDir::new("comparison-equivalence", label);
        let fixture_root = temp.path().join("fixture-copy");
        fs::create_dir_all(&fixture_root).expect("create temporary fixture copy root");
        assert!(fixture_root.starts_with(temp.path()));
        assert!(
            !fixture_root.starts_with(&checked_in),
            "temporary fixture copy must never be inside the checked-in set"
        );
        assert_ne!(fixture_root, checked_in);

        for root_name in ROOT_NAMES {
            let source = checked_in.join(root_name);
            let destination = fixture_root.join(root_name);
            let source_snapshot = snapshot_tree(&source);
            copy_tree(&source, &destination);
            assert_eq!(
                snapshot_tree(&destination),
                source_snapshot,
                "temporary fixture copy for {root_name} must match the checked-in set unchanged"
            );
        }

        let template = fs::read_to_string(checked_in.join("config.toml.template"))
            .expect("read checked-in configuration template");
        let mut rewritten = template;
        for (marker, root_name) in ROOT_MARKERS {
            assert_eq!(
                rewritten.matches(marker).count(),
                1,
                "configuration template must contain root marker {marker:?} exactly once"
            );
            let replacement = fixture_root.join(root_name).display().to_string();
            rewritten = rewritten.replace(marker, &replacement);
        }
        for (marker, _) in ROOT_MARKERS {
            assert!(
                !rewritten.contains(marker),
                "rewritten configuration must replace root marker {marker:?}"
            );
        }

        let config_dir = temp.path().join("config");
        fs::create_dir_all(&config_dir).expect("create temporary configuration directory");
        let config_path = config_dir.join("config.toml");
        assert!(config_path.starts_with(temp.path()));
        assert!(!config_path.starts_with(&fixture_root));
        fs::write(&config_path, rewritten).expect("write temporary configuration");

        let home = temp.path().join("synthetic-home");
        let xdg_config_home = temp.path().join("synthetic-xdg-config");
        fs::create_dir_all(&home).expect("create synthetic HOME");
        fs::create_dir_all(&xdg_config_home).expect("create synthetic XDG_CONFIG_HOME");
        assert!(home.starts_with(temp.path()));
        assert!(xdg_config_home.starts_with(temp.path()));

        let fixture = Self {
            temp,
            checked_in,
            fixture_root,
            config_path,
            home,
            xdg_config_home,
        };
        fixture.assert_explicit_temporary_roots();
        fixture
    }

    fn temp_root(&self) -> &Path {
        self.temp.path()
    }

    fn assert_explicit_temporary_roots(&self) {
        let profiles = ConfigFile::new(self.config_path.clone())
            .profiles()
            .expect("rewritten synthetic configuration must be valid");
        assert!(
            !profiles.qidi_studio_roots().is_empty(),
            "qidi_studio_roots must be non-empty and explicit"
        );
        assert!(
            !profiles.orca_slicer_roots().is_empty(),
            "orca_slicer_roots must be non-empty and explicit"
        );
        assert_eq!(
            profiles.qidi_studio_roots(),
            &[
                self.fixture_root.join("qidi-bundled"),
                self.fixture_root.join("qidi-user"),
            ]
        );
        assert_eq!(
            profiles.orca_slicer_roots(),
            &[
                self.fixture_root.join("orca-bundled"),
                self.fixture_root.join("orca-user"),
            ]
        );
        for root in profiles
            .qidi_studio_roots()
            .iter()
            .chain(profiles.orca_slicer_roots().iter())
        {
            assert!(root.is_absolute(), "root must be absolute");
            assert!(root.is_dir(), "root must exist: {}", root.display());
            assert!(
                root.starts_with(&self.fixture_root),
                "root must point at the temporary fixture copy: {}",
                root.display()
            );
            assert!(
                !root.starts_with(&self.checked_in),
                "root must never point at the checked-in fixture set: {}",
                root.display()
            );
            assert!(
                root.starts_with(self.temp_root()),
                "root must stay inside the test-owned temporary directory: {}",
                root.display()
            );
        }
    }

    fn assert_clean_output(&self, text: &str, context: &str) {
        for token in SENTINEL_TOKENS {
            assert!(
                !text.contains(token),
                "{context}: leaked sentinel token {token:?}: {text}"
            );
        }
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut forbidden_paths = vec![
            self.temp_root().display().to_string(),
            self.checked_in.display().to_string(),
            manifest_dir.display().to_string(),
        ];
        if let Ok(canonical) = self.temp_root().canonicalize() {
            forbidden_paths.push(canonical.display().to_string());
        }
        if let Ok(canonical) = self.checked_in.canonicalize() {
            forbidden_paths.push(canonical.display().to_string());
        }
        if let Ok(canonical) = manifest_dir.canonicalize() {
            forbidden_paths.push(canonical.display().to_string());
        }
        for path in forbidden_paths {
            assert!(
                !text.contains(&path),
                "{context}: leaked absolute path {path:?}: {text}"
            );
        }
    }

    fn qidic(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_qidic"));
        command
            .current_dir(self.temp_root())
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg_config_home)
            .env_remove("QIDIC_CONFIG");
        command
    }
}

struct InterfaceCopies {
    checked_in: PathBuf,
    checked_in_before: BTreeMap<PathBuf, SnapshotEntry>,
    cli: SharedFixtureCopy,
    mcp: SharedFixtureCopy,
    cli_fixture_before: BTreeMap<PathBuf, SnapshotEntry>,
    mcp_fixture_before: BTreeMap<PathBuf, SnapshotEntry>,
}

impl InterfaceCopies {
    fn new(label: &str) -> Self {
        let checked_in = checked_in_fixture_dir();
        let checked_in_before = snapshot_tree(&checked_in);
        let cli = SharedFixtureCopy::new(&format!("{label}-cli"));
        let mcp = SharedFixtureCopy::new(&format!("{label}-mcp"));

        assert_ne!(cli.temp_root(), mcp.temp_root());
        assert!(!cli.temp_root().starts_with(mcp.temp_root()));
        assert!(!mcp.temp_root().starts_with(cli.temp_root()));
        assert_ne!(cli.fixture_root, mcp.fixture_root);
        assert_ne!(cli.config_path, mcp.config_path);
        assert_ne!(cli.home, mcp.home);
        assert_ne!(cli.xdg_config_home, mcp.xdg_config_home);
        assert!(cli.temp_root().starts_with(std::env::temp_dir()));
        assert!(mcp.temp_root().starts_with(std::env::temp_dir()));
        assert!(!cli.fixture_root.starts_with(&checked_in));
        assert!(!mcp.fixture_root.starts_with(&checked_in));

        let cli_fixture_before = snapshot_tree(&cli.fixture_root);
        let mcp_fixture_before = snapshot_tree(&mcp.fixture_root);
        Self {
            checked_in,
            checked_in_before,
            cli,
            mcp,
            cli_fixture_before,
            mcp_fixture_before,
        }
    }

    fn assert_unchanged(&self) {
        assert_eq!(
            snapshot_tree(&self.checked_in),
            self.checked_in_before,
            "the checked-in shared fixture set must remain unchanged"
        );
        assert_eq!(
            snapshot_tree(&self.cli.fixture_root),
            self.cli_fixture_before,
            "the CLI temporary fixture copy must remain unchanged"
        );
        assert_eq!(
            snapshot_tree(&self.mcp.fixture_root),
            self.mcp_fixture_before,
            "the MCP temporary fixture copy must remain unchanged"
        );
    }
}

#[derive(Clone, Copy)]
struct SelectorSpec {
    slicer: &'static str,
    kind: &'static str,
    origin: Option<&'static str>,
    id: &'static str,
}

struct ComparisonCase {
    label: &'static str,
    left: SelectorSpec,
    right: SelectorSpec,
    expected_left_name: &'static str,
    expected_right_name: &'static str,
    expected_slicers: (Slicer, Slicer),
    expected_origins: (PresetOrigin, PresetOrigin),
    expected_paths: &'static [&'static str],
}

const DIFFERENCES_CASES: [ComparisonCase; 3] = [
    ComparisonCase {
        label: "differences-qidi",
        left: SelectorSpec {
            slicer: "qidi_studio",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-qidi-left",
        },
        right: SelectorSpec {
            slicer: "qidi_studio",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-qidi-right",
        },
        expected_left_name: "Differences QIDI Left",
        expected_right_name: "Differences QIDI Right",
        expected_slicers: (Slicer::QidiStudio, Slicer::QidiStudio),
        expected_origins: (PresetOrigin::User, PresetOrigin::User),
        expected_paths: &["brim_width", "features", "infill.pattern", "layer_height"],
    },
    ComparisonCase {
        label: "differences-orca",
        left: SelectorSpec {
            slicer: "orca_slicer",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-orca-left",
        },
        right: SelectorSpec {
            slicer: "orca_slicer",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-orca-right",
        },
        expected_left_name: "Differences Orca Left",
        expected_right_name: "Differences Orca Right",
        expected_slicers: (Slicer::OrcaSlicer, Slicer::OrcaSlicer),
        expected_origins: (PresetOrigin::User, PresetOrigin::User),
        expected_paths: &["extra", "gcode.flavor", "speed", "tags"],
    },
    ComparisonCase {
        label: "differences-cross-slicer",
        left: SelectorSpec {
            slicer: "qidi_studio",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-cross-slicer-qidi",
        },
        right: SelectorSpec {
            slicer: "orca_slicer",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-cross-slicer-orca",
        },
        expected_left_name: "Cross Slicer Differences QIDI",
        expected_right_name: "Cross Slicer Differences Orca",
        expected_slicers: (Slicer::QidiStudio, Slicer::OrcaSlicer),
        expected_origins: (PresetOrigin::User, PresetOrigin::User),
        expected_paths: &[
            "layer_height",
            "orca_only",
            "qidi_only",
            "shared_object.left_specific",
            "shared_object.right_specific",
        ],
    },
];

const SAME_NAME_CASE: ComparisonCase = ComparisonCase {
    label: "cross-slicer-same-name-process",
    left: SelectorSpec {
        slicer: "qidi_studio",
        kind: "process",
        origin: Some("bundled"),
        id: "QIDIStudio/process/cross-slicer-same-name-process-qidi",
    },
    right: SelectorSpec {
        slicer: "orca_slicer",
        kind: "process",
        origin: Some("user"),
        id: "process/cross-slicer-same-name-process-orca",
    },
    expected_left_name: "Cross Slicer Same Name Process",
    expected_right_name: "Cross Slicer Same Name Process",
    expected_slicers: (Slicer::QidiStudio, Slicer::OrcaSlicer),
    expected_origins: (PresetOrigin::Bundled, PresetOrigin::User),
    expected_paths: &["origin_probe", "speed"],
};

fn push_selector(command: &mut Command, prefix: &str, selector: SelectorSpec) {
    command
        .arg(format!("--{prefix}-slicer"))
        .arg(selector.slicer)
        .arg(format!("--{prefix}-kind"))
        .arg(selector.kind);
    if let Some(origin) = selector.origin {
        command.arg(format!("--{prefix}-origin")).arg(origin);
    }
    command.arg(format!("--{prefix}-id")).arg(selector.id);
}

fn selector_value(selector: SelectorSpec) -> Value {
    let mut value = json!({
        "slicer": selector.slicer,
        "kind": selector.kind,
        "id": selector.id
    });
    if let Some(origin) = selector.origin {
        value["origin"] = json!(origin);
    }
    value
}

fn comparison_arguments(left: SelectorSpec, right: SelectorSpec) -> Value {
    json!({
        "left": selector_value(left),
        "right": selector_value(right)
    })
}

struct CliOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_bounded(mut command: Command, context: &str) -> CliOutput {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{context}: spawn qidic child process: {error}"));
    let stdout = child.stdout.take().expect("CLI child stdout pipe");
    let stderr = child.stderr.take().expect("CLI child stderr pipe");

    let stdout_thread = thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut stdout = stdout;
        stdout
            .read_to_end(&mut bytes)
            .expect("read CLI child stdout");
        bytes
    });
    let stderr_thread = thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut stderr = stderr;
        stderr
            .read_to_end(&mut bytes)
            .expect("read CLI child stderr");
        bytes
    });

    let deadline = Instant::now() + PROCESS_TIMEOUT;
    let status = loop {
        match child
            .try_wait()
            .unwrap_or_else(|error| panic!("{context}: poll qidic child process: {error}"))
        {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                panic!("{context}: qidic child process did not exit within {PROCESS_TIMEOUT:?}");
            }
            None => thread::sleep(Duration::from_millis(10)),
        }
    };

    let stdout = stdout_thread
        .join()
        .unwrap_or_else(|_| panic!("{context}: join CLI stdout reader"));
    let stderr = stderr_thread
        .join()
        .unwrap_or_else(|_| panic!("{context}: join CLI stderr reader"));
    CliOutput {
        status,
        stdout,
        stderr,
    }
}

fn cli_compare_json(
    fixture: &SharedFixtureCopy,
    left: SelectorSpec,
    right: SelectorSpec,
    context: &str,
) -> Value {
    let mut command = fixture.qidic();
    command.args(["profiles", "compare"]);
    push_selector(&mut command, "left", left);
    push_selector(&mut command, "right", right);
    command.arg("--config").arg(&fixture.config_path);
    command.args(["--format", "json"]);

    let output = run_bounded(command, &format!("CLI {context}"));
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 CLI stderr");
    fixture.assert_clean_output(&stderr, &format!("{context} CLI stderr"));
    assert_eq!(
        output.status.code(),
        Some(0),
        "{context}: CLI comparison must exit 0, stderr: {stderr}"
    );
    assert!(
        stderr.is_empty(),
        "{context}: completed CLI comparison must not write stderr: {stderr}"
    );

    let stdout = String::from_utf8(output.stdout).expect("UTF-8 CLI stdout");
    fixture.assert_clean_output(&stdout, &format!("{context} CLI stdout"));
    let value: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("{context}: CLI stdout must be one JSON document: {error}"));
    assert!(
        value.is_object(),
        "{context}: CLI stdout must decode to a comparison object: {stdout}"
    );
    value
}

struct McpClient {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<(Value, String), String>>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<String>>,
    next_id: u64,
}

impl McpClient {
    fn start(fixture: &SharedFixtureCopy) -> Self {
        let mut child = fixture
            .qidic()
            .args(["serve", "--config"])
            .arg(&fixture.config_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn qidic serve as a child process");
        let stdin = child.stdin.take().expect("MCP stdin");
        let stdout = child.stdout.take().expect("MCP stdout");
        let stderr = child.stderr.take().expect("MCP stderr");

        let stderr_thread = thread::spawn(move || {
            let mut text = String::new();
            let mut stderr = stderr;
            stderr
                .read_to_string(&mut text)
                .expect("read MCP child stderr");
            text
        });

        let (sender, receiver) = mpsc::channel();
        let stdout_thread = thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let message = match line {
                    Ok(line) => parse_protocol_line(&line),
                    Err(error) => Err(format!("read MCP stdout: {error}")),
                };
                if sender.send(message).is_err() {
                    break;
                }
            }
        });

        let mut client = Self {
            child: Some(child),
            stdin: Some(stdin),
            lines: receiver,
            stdout_thread: Some(stdout_thread),
            stderr: Some(stderr_thread),
            next_id: 1,
        };

        let (initialize, initialize_raw) = client.request(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "qidi-mcp-comparison-equivalence-test", "version": "0.1.0"}
            }
        }));
        fixture.assert_clean_output(&initialize_raw, "MCP initialize response");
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
                Ok(Ok((value, raw))) => {
                    assert!(
                        value.get("jsonrpc") == Some(&json!("2.0")),
                        "MCP stdout line must be JSON-RPC 2.0: {raw}"
                    );
                    if value.get("id") == Some(&expected_id) {
                        return (value, raw);
                    }
                }
                Ok(Err(error)) => panic!("{error}"),
                Err(RecvTimeoutError::Timeout) => {
                    panic!("timed out waiting for MCP response id {expected_id}")
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("MCP server closed before responding to id {expected_id}")
                }
            }
        }
    }

    fn call_profiles_compare(
        &mut self,
        left: SelectorSpec,
        right: SelectorSpec,
    ) -> (Value, String) {
        let id = self.next_id;
        self.next_id += 1;
        let (response, raw) = self.request(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": "profiles_compare",
                "arguments": comparison_arguments(left, right)
            }
        }));
        assert!(
            response.get("error").is_none(),
            "unexpected MCP protocol error: {response}"
        );
        (response, raw)
    }

    fn stop(mut self) -> String {
        drop(self.stdin.take());
        let deadline = Instant::now() + PROCESS_TIMEOUT;
        let status = loop {
            if let Some(status) = self
                .child
                .as_mut()
                .expect("MCP child running")
                .try_wait()
                .expect("poll MCP server")
            {
                self.child.take();
                break status;
            }
            if Instant::now() >= deadline {
                let mut child = self.child.take().expect("MCP child running");
                let _ = child.kill();
                let _ = child.wait();
                if let Some(handle) = self.stdout_thread.take() {
                    let _ = handle.join();
                }
                if let Some(handle) = self.stderr.take() {
                    let _ = handle.join();
                }
                panic!("MCP server did not exit after stdin closed within {PROCESS_TIMEOUT:?}");
            }
            thread::sleep(Duration::from_millis(10));
        };
        assert!(status.success(), "MCP server exited with {status:?}");

        let deadline = Instant::now() + PROTOCOL_TIMEOUT;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or(Duration::ZERO);
        match self.lines.recv_timeout(remaining) {
            Ok(Ok((_, raw))) => {
                panic!("unexpected extra MCP stdout line after shutdown: {raw}")
            }
            Ok(Err(error)) => panic!("{error}"),
            Err(RecvTimeoutError::Disconnected) => {}
            Err(RecvTimeoutError::Timeout) => {
                panic!("MCP stdout did not close after the server exited")
            }
        }
        if let Some(handle) = self.stdout_thread.take() {
            handle.join().expect("join MCP stdout reader");
        }
        let stderr = self
            .stderr
            .take()
            .expect("stderr handle")
            .join()
            .expect("join MCP stderr reader");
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
        if let Some(handle) = self.stdout_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
    }
}

fn parse_protocol_line(line: &str) -> Result<(Value, String), String> {
    if line.trim().is_empty() {
        return Err(format!("non-protocol MCP stdout line {line:?}"));
    }
    let value: Value = serde_json::from_str(line)
        .map_err(|error| format!("non-protocol MCP stdout line {line:?}: {error}"))?;
    if !value.is_object() || value.get("jsonrpc") != Some(&json!("2.0")) {
        return Err(format!("non-protocol MCP stdout line {line:?}"));
    }
    Ok((value, line.to_string()))
}

fn decode_mcp_comparison(response: &Value, context: &str) -> (Value, ComparisonResult) {
    assert!(
        response.get("error").is_none(),
        "{context}: unexpected MCP error: {response}"
    );
    let result = response["result"]
        .as_object()
        .unwrap_or_else(|| panic!("{context}: MCP tool result must be an object: {response}"));
    assert_eq!(
        result["isError"], false,
        "{context}: MCP profiles_compare must succeed: {response}"
    );
    let structured = result["structuredContent"].clone();
    let content = result["content"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: MCP tool content must be an array: {response}"));
    assert_eq!(
        content.len(),
        1,
        "{context}: MCP tool content must contain one item: {response}"
    );
    let text = content[0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{context}: MCP tool text content must be a string: {response}"));
    let decoded_text: Value = serde_json::from_str(text)
        .unwrap_or_else(|error| panic!("{context}: decode MCP tool text content: {error}"));
    assert_eq!(
        decoded_text, structured,
        "{context}: MCP text content must match structuredContent"
    );
    let typed: ComparisonResult = serde_json::from_value(structured.clone())
        .unwrap_or_else(|error| panic!("{context}: decode MCP comparison result: {error}"));
    (structured, typed)
}

fn difference_paths(result: &ComparisonResult) -> Vec<String> {
    result
        .differences
        .iter()
        .map(|difference| difference.path.join("."))
        .collect()
}

fn assert_case_equivalence(
    fixtures: &InterfaceCopies,
    mcp: &mut McpClient,
    case: &ComparisonCase,
) -> (ComparisonResult, ComparisonResult) {
    let cli_value = cli_compare_json(&fixtures.cli, case.left, case.right, case.label);
    let cli_result: ComparisonResult = serde_json::from_value(cli_value.clone())
        .unwrap_or_else(|error| panic!("{}: decode CLI comparison JSON: {error}", case.label));

    let (response, raw_response) = mcp.call_profiles_compare(case.left, case.right);
    fixtures
        .mcp
        .assert_clean_output(&raw_response, &format!("{} MCP response", case.label));
    let (mcp_value, mcp_result) = decode_mcp_comparison(&response, case.label);

    assert_eq!(
        mcp_value, cli_value,
        "{}: decoded CLI JSON and MCP structured result must match",
        case.label
    );
    assert_eq!(
        mcp_result, cli_result,
        "{}: decoded CLI and MCP comparison results must match",
        case.label
    );
    assert_eq!(
        mcp_result.left, cli_result.left,
        "{}: MCP left reference must match CLI",
        case.label
    );
    assert_eq!(
        mcp_result.right, cli_result.right,
        "{}: MCP right reference must match CLI",
        case.label
    );
    assert_eq!(
        mcp_result.differences, cli_result.differences,
        "{}: MCP differences and ordering must match CLI",
        case.label
    );
    assert_eq!(
        mcp_result.summary, cli_result.summary,
        "{}: MCP summary must match CLI",
        case.label
    );
    assert_eq!(
        mcp_result.diagnostics, cli_result.diagnostics,
        "{}: MCP diagnostics must match CLI",
        case.label
    );

    let expected_paths: Vec<String> = case
        .expected_paths
        .iter()
        .map(|path| path.to_string())
        .collect();
    let expected_count = case.expected_paths.len();
    for (interface, result) in [("CLI", &cli_result), ("MCP", &mcp_result)] {
        assert_eq!(
            result.left.slicer, case.expected_slicers.0,
            "{interface} {} left slicer",
            case.label
        );
        assert_eq!(
            result.right.slicer, case.expected_slicers.1,
            "{interface} {} right slicer",
            case.label
        );
        assert_eq!(
            result.left.origin, case.expected_origins.0,
            "{interface} {} left origin",
            case.label
        );
        assert_eq!(
            result.right.origin, case.expected_origins.1,
            "{interface} {} right origin",
            case.label
        );
        assert_eq!(
            result.left.kind,
            PresetKind::Process,
            "{interface} {} left kind",
            case.label
        );
        assert_eq!(
            result.right.kind,
            PresetKind::Process,
            "{interface} {} right kind",
            case.label
        );
        assert_eq!(
            result.left.id, case.left.id,
            "{interface} {} left identity",
            case.label
        );
        assert_eq!(
            result.right.id, case.right.id,
            "{interface} {} right identity",
            case.label
        );
        assert_eq!(
            result.left.name, case.expected_left_name,
            "{interface} {} left name",
            case.label
        );
        assert_eq!(
            result.right.name, case.expected_right_name,
            "{interface} {} right name",
            case.label
        );
        assert_eq!(
            difference_paths(result),
            expected_paths,
            "{interface} {} difference ordering",
            case.label
        );
        assert_eq!(
            result.differences.len(),
            expected_count,
            "{interface} {} difference count",
            case.label
        );
        assert_eq!(
            result.summary.difference_count, expected_count,
            "{interface} {} summary difference count",
            case.label
        );
        assert!(
            result.diagnostics.is_empty(),
            "{interface} {} must report no comparison diagnostics: {:?}",
            case.label,
            result.diagnostics
        );
    }

    (cli_result, mcp_result)
}

#[test]
fn cli_json_and_mcp_results_match_over_shared_fixture_differences() {
    let fixtures = InterfaceCopies::new("differences");
    let mut mcp = McpClient::start(&fixtures.mcp);
    for case in &DIFFERENCES_CASES {
        assert_case_equivalence(&fixtures, &mut mcp, case);
    }
    let stderr = mcp.stop();
    fixtures
        .mcp
        .assert_clean_output(&stderr, "MCP server stderr");
    fixtures.assert_unchanged();
}

#[test]
fn cross_slicer_same_display_name_pair_keeps_distinct_identity_in_cli_and_mcp() {
    let fixtures = InterfaceCopies::new("same-name");
    let mut mcp = McpClient::start(&fixtures.mcp);
    let (cli_result, mcp_result) = assert_case_equivalence(&fixtures, &mut mcp, &SAME_NAME_CASE);

    for (interface, result) in [("CLI", &cli_result), ("MCP", &mcp_result)] {
        assert_eq!(
            result.left.name, result.right.name,
            "{interface}: the pair must share the display name"
        );
        assert_eq!(
            result.left.name, "Cross Slicer Same Name Process",
            "{interface}: unexpected left display name"
        );
        assert_eq!(
            result.right.name, "Cross Slicer Same Name Process",
            "{interface}: unexpected right display name"
        );
        assert_eq!(
            result.left.slicer,
            Slicer::QidiStudio,
            "{interface}: left side must report the QIDI Studio slicer"
        );
        assert_eq!(
            result.right.slicer,
            Slicer::OrcaSlicer,
            "{interface}: right side must report the OrcaSlicer slicer"
        );
        assert_ne!(
            result.left.slicer, result.right.slicer,
            "{interface}: the two sides must not be treated as the same slicer identity"
        );
        assert_eq!(
            result.left.origin,
            PresetOrigin::Bundled,
            "{interface}: left side must report the bundled origin"
        );
        assert_eq!(
            result.right.origin,
            PresetOrigin::User,
            "{interface}: right side must report the user origin"
        );
        assert_ne!(
            result.left.origin, result.right.origin,
            "{interface}: the two sides must report distinct origins"
        );
        assert_eq!(
            result.left.id, "QIDIStudio/process/cross-slicer-same-name-process-qidi",
            "{interface}: unexpected left identity"
        );
        assert_eq!(
            result.right.id, "process/cross-slicer-same-name-process-orca",
            "{interface}: unexpected right identity"
        );
        assert_ne!(
            result.left.id, result.right.id,
            "{interface}: the two sides must keep distinct identities"
        );
        let origin_probe = &result.differences[0];
        assert_eq!(
            origin_probe.path,
            vec!["origin_probe".to_string()],
            "{interface}: origin probe must be the first difference"
        );
        assert_eq!(
            origin_probe.left.value,
            json!("qidi-bundled"),
            "{interface}: left origin probe value"
        );
        assert_eq!(
            origin_probe.right.value,
            json!("orca-user"),
            "{interface}: right origin probe value"
        );
    }

    let stderr = mcp.stop();
    fixtures
        .mcp
        .assert_clean_output(&stderr, "MCP server stderr");
    fixtures.assert_unchanged();
}
