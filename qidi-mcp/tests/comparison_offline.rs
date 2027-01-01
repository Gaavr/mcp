//! Negative offline profile comparison tests.
//!
//! This dedicated integration test binary is the only test binary that mutates
//! process environment. Every test holds one binary-wide serialization guard,
//! so no libtest sibling thread can run while the process environment is
//! mutated. Environment-dependent tests install sentinel slicer executables on
//! `PATH` and recording proxy variables behind a guard that restores the
//! previous environment on drop, and point `HOME` and `XDG_CONFIG_HOME` at
//! test-owned synthetic directories. Comparisons are observed through the
//! shared comparison service and composition seam and through the in-process
//! CLI and MCP comparison entry points; no separate `qidic` child process is
//! started.

mod support;

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use qidi_mcp::cli::{OutputFormat, ProfilesCompareInput, profiles_compare_entry};
use qidi_mcp::comparison::handle_comparison;
use qidi_mcp::config::ConfigFile;
use qidi_mcp::mcp::{ComparisonToolOutcome, profiles_compare_tool_entry};
use qidi_mcp::model::{
    ComparisonRequest, ComparisonResult, Error, PresetKind, PresetOrigin, ProfileSelector, Slicer,
};
use qidi_mcp::services::{Composition, PrinterCollaborators};
use serde_json::{Value, json};

use support::{RecordingCollaborators, TempDir};

const SYSTEM_VARIABLES: [&str; 3] = ["PATH", "HOME", "XDG_CONFIG_HOME"];

const PROXY_SET_VARIABLES: [&str; 6] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
];

const PROXY_REMOVE_VARIABLES: [&str; 2] = ["NO_PROXY", "no_proxy"];

const PROXY_VARIABLES: [&str; 8] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

const SLICER_EXECUTABLE_NAMES: [&str; 14] = [
    "QIDIStudio",
    "QIDI Studio",
    "qidi-studio",
    "qidi_studio",
    "qidistudio",
    "QIDIStudio-cli",
    "qidi-studio-cli",
    "OrcaSlicer",
    "Orca Slicer",
    "orca-slicer",
    "orca_slicer",
    "orcaslicer",
    "OrcaSlicer-cli",
    "orca-slicer-cli",
];

const REQUIRED_COMPARISON_PATH_MODULES: [&str; 10] = [
    "comparison.rs",
    "services.rs",
    "profiles.rs",
    "index.rs",
    "config.rs",
    "roots.rs",
    "qidi.rs",
    "orca.rs",
    "cli.rs",
    "mcp.rs",
];

fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create synthetic fixture directory");
    }
    fs::write(path, value.to_string()).expect("write synthetic fixture");
}

struct Fixtures {
    qidi_root: PathBuf,
    orca_root: PathBuf,
}

impl Fixtures {
    fn new(base: &Path) -> Self {
        let qidi_root = base.join("synthetic-qidi-user");
        let orca_root = base.join("synthetic-orca-user");
        assert!(qidi_root.is_absolute() && !qidi_root.as_os_str().is_empty());
        assert!(orca_root.is_absolute() && !orca_root.as_os_str().is_empty());

        write_json(
            &qidi_root.join("process/Left.json"),
            &json!({
                "type": "process",
                "name": "Left",
                "from": "User",
                "instantiation": "true",
                "speed": 100,
                "layer": { "height": 0.2 }
            }),
        );
        write_json(
            &qidi_root.join("process/Broken.json"),
            &json!({
                "type": "process",
                "name": "Broken",
                "from": "User",
                "inherits": "Missing Parent",
                "instantiation": "true",
                "speed": 100
            }),
        );
        write_json(
            &orca_root.join("process/Right.json"),
            &json!({
                "type": "process",
                "name": "Right",
                "from": "User",
                "instantiation": "true",
                "speed": 200,
                "layer": { "height": 0.3 }
            }),
        );

        Self {
            qidi_root,
            orca_root,
        }
    }

    fn write_config(&self, base: &Path, name: &str, printer_section: &str) -> PathBuf {
        let path = base.join(name);
        let contents = format!(
            "{}\n\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
            printer_section.trim_end(),
            self.qidi_root.display(),
            self.orca_root.display(),
        );
        fs::write(&path, contents).expect("write synthetic configuration");
        path
    }
}

fn selector(
    slicer: Slicer,
    kind: PresetKind,
    origin: Option<PresetOrigin>,
    id: &str,
) -> ProfileSelector {
    ProfileSelector {
        slicer,
        kind,
        origin,
        id: id.to_string(),
    }
}

fn success_request() -> ComparisonRequest {
    ComparisonRequest {
        left: selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Left",
        ),
        right: selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Right",
        ),
    }
}

fn failure_request() -> ComparisonRequest {
    ComparisonRequest {
        left: selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Broken",
        ),
        right: selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Right",
        ),
    }
}

fn assert_successful_comparison(composition: &Composition) {
    let service = composition.comparison_service();
    let services = composition.services();
    let request = success_request();

    let result = handle_comparison(&service, &request).expect("successful comparison must succeed");
    assert_eq!(result.left.name, "Left");
    assert_eq!(result.right.name, "Right");
    assert_eq!(result.right.slicer, Slicer::OrcaSlicer);
    assert_eq!(result.summary.difference_count, 2);
    assert!(result.diagnostics.is_empty());

    let through_services = services
        .profiles_compare(&request)
        .expect("successful comparison through services must succeed");
    assert_eq!(through_services, result);
}

fn assert_failing_comparison(composition: &Composition) {
    let service = composition.comparison_service();
    let services = composition.services();
    let request = failure_request();

    let error = handle_comparison(&service, &request).expect_err("broken comparison must fail");
    assert!(
        matches!(&error, Error::Preset { .. }),
        "broken comparison must fail as a preset error, got {error:?}"
    );
    assert!(
        error.message().contains("missing parent"),
        "unexpected failure message: {}",
        error.message()
    );

    let through_services = services
        .profiles_compare(&request)
        .expect_err("broken comparison through services must fail");
    assert_eq!(through_services, error);
}

fn exercise_successful_and_failing_comparisons(composition: &Composition) {
    assert_successful_comparison(composition);
    assert_failing_comparison(composition);
}

fn request_json(request: &ComparisonRequest) -> Value {
    serde_json::to_value(request).expect("serialize comparison request")
}

fn assert_cli_entry_success(case: &OfflineCase<'_>) {
    let input = ProfilesCompareInput {
        config_path: case.config_path().to_path_buf(),
        request: success_request(),
        format: OutputFormat::Json,
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exit = profiles_compare_entry(&input, case.collaborators.clone(), &mut stdout, &mut stderr);
    let stderr_text = String::from_utf8_lossy(&stderr);
    assert_eq!(
        exit,
        ExitCode::SUCCESS,
        "in-process CLI comparison must exit zero for a successful comparison; stderr: {stderr_text}"
    );
    assert!(
        stderr.is_empty(),
        "in-process CLI comparison must not write stderr: {stderr_text}"
    );
    let result: ComparisonResult = serde_json::from_slice(&stdout)
        .unwrap_or_else(|error| panic!("in-process CLI comparison must print JSON: {error}"));
    assert_eq!(result.left.name, "Left");
    assert_eq!(result.right.name, "Right");
    assert_eq!(result.right.slicer, Slicer::OrcaSlicer);
    assert_eq!(result.summary.difference_count, 2);
    assert!(result.diagnostics.is_empty());
}

fn assert_cli_entry_failure(case: &OfflineCase<'_>) {
    let input = ProfilesCompareInput {
        config_path: case.config_path().to_path_buf(),
        request: failure_request(),
        format: OutputFormat::Json,
    };
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exit = profiles_compare_entry(&input, case.collaborators.clone(), &mut stdout, &mut stderr);
    let stderr_text = String::from_utf8_lossy(&stderr);
    assert_ne!(
        exit,
        ExitCode::SUCCESS,
        "in-process CLI comparison must exit nonzero for a broken preset chain"
    );
    assert!(
        stdout.is_empty(),
        "in-process CLI comparison must not print a partial result"
    );
    assert!(
        stderr_text.contains("Error [preset]:"),
        "in-process CLI failure must be a preset error, got: {stderr_text}"
    );
    assert!(
        stderr_text.contains("missing parent"),
        "in-process CLI failure must identify the broken inheritance chain: {stderr_text}"
    );
    assert!(
        !stderr_text.contains("invalid_printer_config"),
        "in-process CLI failure must not be caused by printer configuration: {stderr_text}"
    );
}

fn assert_mcp_entry_success(case: &OfflineCase<'_>) {
    let input = request_json(&success_request());
    let mut output = Vec::new();
    let outcome = profiles_compare_tool_entry(
        &input,
        case.config_path(),
        case.collaborators.clone(),
        &mut output,
    )
    .expect("in-process MCP comparison entry must serialize its payload");
    let result = match outcome {
        ComparisonToolOutcome::Comparison(result) => result,
        ComparisonToolOutcome::Error(error) => {
            panic!("in-process MCP comparison must succeed, got {error:?}")
        }
    };
    assert_eq!(result.left.name, "Left");
    assert_eq!(result.right.name, "Right");
    assert_eq!(result.right.slicer, Slicer::OrcaSlicer);
    assert_eq!(result.summary.difference_count, 2);
    assert!(result.diagnostics.is_empty());
    let payload: Value =
        serde_json::from_slice(&output).expect("in-process MCP comparison must write JSON");
    assert_eq!(
        payload,
        serde_json::to_value(&result).expect("serialize MCP comparison result")
    );
}

fn assert_mcp_entry_failure(case: &OfflineCase<'_>) {
    let input = request_json(&failure_request());
    let mut output = Vec::new();
    let outcome = profiles_compare_tool_entry(
        &input,
        case.config_path(),
        case.collaborators.clone(),
        &mut output,
    )
    .expect("in-process MCP comparison entry must serialize error payload");
    let error = match outcome {
        ComparisonToolOutcome::Error(error) => error,
        ComparisonToolOutcome::Comparison(result) => {
            panic!("in-process MCP comparison of broken chain must fail, got {result:?}")
        }
    };
    assert!(
        matches!(&error, Error::Preset { .. }),
        "in-process MCP failure must be a preset error, got {error:?}"
    );
    assert!(
        error.message().contains("missing parent"),
        "in-process MCP failure must identify the broken inheritance chain: {}",
        error.message()
    );
    let payload: Value =
        serde_json::from_slice(&output).expect("in-process MCP error must write JSON");
    assert_eq!(payload["kind"], json!("preset"));
    assert_eq!(payload["message"], json!(error.message()));
}

fn assert_successful_entry_points(case: &OfflineCase<'_>) {
    assert_cli_entry_success(case);
    assert_mcp_entry_success(case);
}

fn assert_failing_entry_points(case: &OfflineCase<'_>) {
    assert_cli_entry_failure(case);
    assert_mcp_entry_failure(case);
}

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

    fn received_bytes(&self) -> usize {
        self.received_bytes.load(Ordering::SeqCst)
    }

    fn violation(&self) -> Option<String> {
        let accepted = self.accepted();
        if accepted != 0 {
            return Some(format!(
                "recording listener accepted {accepted} TCP connection(s)"
            ));
        }
        let received_bytes = self.received_bytes();
        if received_bytes != 0 {
            return Some(format!(
                "recording listener received {received_bytes} byte(s)"
            ));
        }
        None
    }

    fn assert_silent(&self, context: &str) {
        support::assert_no_side_effects(context, || self.violation());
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

static TEST_SERIALIZATION: Mutex<()> = Mutex::new(());

/// Binary-wide serialization token.
///
/// Every test in this integration test binary acquires this guard before it
/// creates a temporary directory or touches process environment, so libtest
/// never runs a sibling test thread concurrently with guarded environment
/// mutations. Constructing an [`EnvironmentGuard`] requires this token.
struct SerialGuard {
    _lock: MutexGuard<'static, ()>,
}

impl SerialGuard {
    fn acquire() -> Self {
        let lock = TEST_SERIALIZATION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self { _lock: lock }
    }
}

struct EnvironmentGuard<'a> {
    _serial: &'a SerialGuard,
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl<'a> EnvironmentGuard<'a> {
    fn install(
        serial: &'a SerialGuard,
        shim_dir: &Path,
        proxy_url: &str,
        home: &Path,
        xdg_config_home: &Path,
    ) -> Self {
        let mut saved = Vec::with_capacity(SYSTEM_VARIABLES.len() + PROXY_VARIABLES.len());
        for variable in SYSTEM_VARIABLES {
            saved.push((variable, std::env::var_os(variable)));
        }
        for variable in PROXY_VARIABLES {
            saved.push((variable, std::env::var_os(variable)));
        }

        fs::create_dir_all(home).expect("create synthetic HOME directory");
        fs::create_dir_all(xdg_config_home).expect("create synthetic XDG_CONFIG_HOME directory");

        let original_path = std::env::var_os("PATH").unwrap_or_default();
        let mut shim_path = OsString::from(shim_dir.as_os_str());
        if !original_path.is_empty() {
            shim_path.push(":");
            shim_path.push(original_path);
        }

        // SAFETY: mutating process environment is unsafe because other threads
        // may read it concurrently. `serial` is the binary-wide serialization
        // token held by the calling test, and every test in this binary
        // acquires that same token before its first environment or temporary
        // directory operation, so no sibling test thread runs while the guard
        // is installed. Threads created inside the test (listeners) do not read
        // process environment. The guard restores every saved variable on drop.
        unsafe {
            std::env::set_var("PATH", &shim_path);
            std::env::set_var("HOME", home);
            std::env::set_var("XDG_CONFIG_HOME", xdg_config_home);
            for variable in PROXY_SET_VARIABLES {
                std::env::set_var(variable, proxy_url);
            }
            for variable in PROXY_REMOVE_VARIABLES {
                std::env::remove_var(variable);
            }
        }

        Self {
            _serial: serial,
            saved,
        }
    }

    fn saved_value(&self, variable: &str) -> Option<OsString> {
        self.saved
            .iter()
            .find(|(name, _)| *name == variable)
            .and_then(|(_, value)| value.clone())
    }
}

impl Drop for EnvironmentGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: the guard borrows the binary-wide serialization token, so
        // the owning test still holds it while these values are restored and
        // no sibling test thread is reading process environment.
        unsafe {
            for (variable, value) in self.saved.iter().rev() {
                match value {
                    Some(value) => std::env::set_var(variable, value),
                    None => std::env::remove_var(variable),
                }
            }
        }
    }
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn run_shell_command(command: &str) -> bool {
    Command::new("/bin/sh")
        .arg("-c")
        .arg(command)
        .status()
        .is_ok_and(|status| status.success())
}

fn process_is_running(pid: u32) -> bool {
    run_shell_command(&format!("kill -0 {pid} 2>/dev/null"))
}

fn kill_process(pid: u32, signal: &str) {
    let _ = run_shell_command(&format!("kill {signal} {pid} 2>/dev/null"));
}

fn install_slicer_shims(shim_dir: &Path, marker_path: &Path, pid_path: &Path, release_path: &Path) {
    fs::create_dir_all(shim_dir).expect("create sentinel shim directory");
    let marker = shell_single_quote(&marker_path.to_string_lossy());
    let pids = shell_single_quote(&pid_path.to_string_lossy());
    let release = shell_single_quote(&release_path.to_string_lossy());

    // The shim waits for an explicit release file so liveness never depends
    // on a sleep duration expiring while a test is under load.
    let script = format!(
        "#!/bin/sh\nname=${{0##*/}}\nprintf '%s\\n' \"$name\" >> {marker}\nprintf '%s %s\\n' \"$$\" \"$name\" >> {pids}\nwhile [ ! -e {release} ]; do\n  sleep 0.05\ndone\n"
    );

    for name in SLICER_EXECUTABLE_NAMES {
        let path = shim_dir.join(name);
        fs::write(&path, &script).expect("write sentinel shim");
        let mut permissions = fs::metadata(&path)
            .expect("read sentinel shim metadata")
            .permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).expect("mark sentinel shim executable");
    }
}

struct OfflineEnvironment<'a> {
    _guard: EnvironmentGuard<'a>,
    proxy: RecordingListener,
    shim_dir: PathBuf,
    shim_marker: PathBuf,
    shim_pids: PathBuf,
}

impl<'a> OfflineEnvironment<'a> {
    fn install(serial: &'a SerialGuard, base: &Path) -> Self {
        let shim_dir = base.join("slicer-shims");
        let shim_marker = base.join("slicer-shim.marker");
        let shim_pids = base.join("slicer-shim.pids");
        let shim_release = base.join("slicer-shim.release");
        install_slicer_shims(&shim_dir, &shim_marker, &shim_pids, &shim_release);
        let proxy = RecordingListener::start();
        let guard = EnvironmentGuard::install(
            serial,
            &shim_dir,
            &proxy.url(),
            &base.join("home"),
            &base.join("xdg-config"),
        );
        Self {
            _guard: guard,
            proxy,
            shim_dir,
            shim_marker,
            shim_pids,
        }
    }

    fn shim_dir(&self) -> &Path {
        &self.shim_dir
    }

    fn proxy_url(&self) -> String {
        self.proxy.url()
    }

    fn saved_environment(&self, variable: &str) -> Option<OsString> {
        self._guard.saved_value(variable)
    }

    fn recorded_slicer_processes(&self) -> Vec<(u32, String)> {
        let contents = match fs::read_to_string(&self.shim_pids) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => panic!("read sentinel shim PID file: {error}"),
        };
        contents
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| {
                let (pid, name) = line.trim().split_once(' ')?;
                let pid = pid.parse::<u32>().ok()?;
                Some((pid, name.trim().to_string()))
            })
            .collect()
    }

    fn slicer_processes_recorded_violation(&self) -> Option<String> {
        let recorded = self.recorded_slicer_processes();
        if recorded.is_empty() {
            None
        } else {
            Some(format!(
                "sentinel slicer shims recorded child process(es): {recorded:?}"
            ))
        }
    }

    fn slicer_started_violation(&self) -> Option<String> {
        if self.shim_marker.exists() {
            return Some("a sentinel slicer shim created a marker file".to_string());
        }
        for (pid, name) in self.recorded_slicer_processes() {
            if process_is_running(pid) {
                return Some(format!(
                    "sentinel slicer shim {name} process {pid} is still running"
                ));
            }
        }
        None
    }

    fn proxy_violation(&self) -> Option<String> {
        self.proxy.violation()
    }

    fn assert_no_slicer_processes_recorded(&self, context: &str) {
        support::assert_no_side_effects(context, || self.slicer_processes_recorded_violation());
    }

    #[allow(dead_code)]
    fn assert_no_slicer_started(&self, context: &str) {
        support::assert_no_side_effects(context, || self.slicer_started_violation());
    }

    #[allow(dead_code)]
    fn assert_proxy_silent(&self, context: &str) {
        support::assert_no_side_effects(context, || self.proxy_violation());
    }

    fn remove_slicer_artifacts(&self) {
        let _ = fs::remove_file(&self.shim_marker);
        let _ = fs::remove_file(&self.shim_pids);
    }

    fn terminate_recorded_slicer_processes(&self) {
        for (pid, _) in self.recorded_slicer_processes() {
            if process_is_running(pid) {
                kill_process(pid, "-TERM");
                let deadline = Instant::now() + Duration::from_millis(250);
                while process_is_running(pid) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
                if process_is_running(pid) {
                    kill_process(pid, "-KILL");
                }
            }
        }
    }
}

impl Drop for OfflineEnvironment<'_> {
    fn drop(&mut self) {
        self.terminate_recorded_slicer_processes();
    }
}

/// Minimal temporary synthetic preset case shared by the negative tests.
///
/// It creates synthetic roots with non-empty explicit root lists for both
/// slicers, installs the guarded process environment and recording
/// collaborators, and composes the comparison service through the shared
/// composition seam.
struct OfflineCase<'a> {
    environment: OfflineEnvironment<'a>,
    recorder: RecordingCollaborators,
    collaborators: PrinterCollaborators,
    composition: Composition,
    config_path: PathBuf,
    _dir: TempDir,
}

impl<'a> OfflineCase<'a> {
    fn new(serial: &'a SerialGuard, label: &str, printer_section: &str) -> Self {
        let dir = TempDir::new("comparison-offline", label);
        let fixtures = Fixtures::new(dir.path());
        let environment = OfflineEnvironment::install(serial, dir.path());
        let config_path =
            fixtures.write_config(dir.path(), &format!("{label}.toml"), printer_section);
        let (collaborators, recorder) = RecordingCollaborators::install();
        let composition =
            Composition::with_collaborators(config_path.clone(), collaborators.clone());
        Self {
            environment,
            recorder,
            collaborators,
            composition,
            config_path,
            _dir: dir,
        }
    }

    fn config_path(&self) -> &Path {
        &self.config_path
    }

    /// Poll the whole prohibited-side-effect battery in one settle-grace window.
    fn assert_all_silent(&self, listener: Option<&RecordingListener>, context: &str) {
        support::assert_no_side_effects(context, || {
            self.recorder
                .violation()
                .or_else(|| listener.and_then(RecordingListener::violation))
                .or_else(|| self.environment.proxy_violation())
                .or_else(|| self.environment.slicer_started_violation())
                .or_else(|| self.environment.slicer_processes_recorded_violation())
        });
    }
}

#[test]
fn recording_listener_counts_accepted_connections_and_bytes() {
    let _serial = SerialGuard::acquire();
    let listener = RecordingListener::start();
    listener.assert_silent("before any connection");

    let aborted = TcpStream::connect(listener.addr()).expect("connect aborted probe");
    drop(aborted);
    wait_until("aborted connection", || listener.accepted() >= 1);
    assert_eq!(listener.accepted(), 1);
    assert_eq!(listener.received_bytes(), 0);

    let mut stream = TcpStream::connect(listener.addr()).expect("connect request probe");
    stream
        .write_all(b"GET / HTTP/1.1\r\n\r\n")
        .expect("write probe request");
    drop(stream);
    wait_until("request bytes", || {
        listener.accepted() >= 2 && listener.received_bytes() >= 18
    });
    assert_eq!(listener.accepted(), 2);
    assert_eq!(listener.received_bytes(), 18);
}

fn wait_until(label: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn environment_guard_sets_and_restores_path_proxy_and_synthetic_home() {
    let serial = SerialGuard::acquire();
    let dir = TempDir::new("comparison-offline", "guard-control");
    let environment = OfflineEnvironment::install(&serial, dir.path());

    let shim_dir = environment.shim_dir().to_path_buf();
    let proxy_url = environment.proxy_url();
    let expected_home = dir.path().join("home");
    let expected_xdg_config_home = dir.path().join("xdg-config");

    let mut saved = Vec::new();
    for variable in SYSTEM_VARIABLES {
        saved.push((variable, environment.saved_environment(variable)));
    }
    for variable in PROXY_VARIABLES {
        saved.push((variable, environment.saved_environment(variable)));
    }

    let path = std::env::var_os("PATH").expect("guarded PATH must be set");
    let path_text = path.to_string_lossy().into_owned();
    let expected_prefix = format!("{}{}", shim_dir.display(), ':');
    assert!(
        path_text.starts_with(&expected_prefix),
        "PATH {path_text:?} must begin with {expected_prefix:?}"
    );
    assert_eq!(
        std::env::split_paths(&path).next().as_deref(),
        Some(shim_dir.as_path()),
        "PATH must begin with the sentinel shim directory"
    );

    for variable in PROXY_SET_VARIABLES {
        assert_eq!(
            std::env::var(variable).ok().as_deref(),
            Some(proxy_url.as_str()),
            "{variable} must point at the recording proxy"
        );
    }
    for variable in PROXY_REMOVE_VARIABLES {
        assert_eq!(
            std::env::var_os(variable),
            None,
            "{variable} must be absent while the guard is held"
        );
    }
    assert_eq!(
        std::env::var_os("HOME"),
        Some(expected_home.clone().into_os_string()),
        "HOME must point at the synthetic test home"
    );
    assert_eq!(
        std::env::var_os("XDG_CONFIG_HOME"),
        Some(expected_xdg_config_home.clone().into_os_string()),
        "XDG_CONFIG_HOME must point at the synthetic test config directory"
    );
    assert!(
        expected_home.is_dir(),
        "synthetic HOME directory must exist"
    );
    assert!(
        expected_xdg_config_home.is_dir(),
        "synthetic XDG_CONFIG_HOME directory must exist"
    );

    environment.assert_no_slicer_processes_recorded("before shim control");

    let mut child = Command::new("OrcaSlicer")
        .spawn()
        .expect("spawn sentinel shim through guarded PATH");
    wait_until("sentinel shim marker", || environment.shim_marker.exists());
    wait_until("sentinel shim PID", || {
        !environment.recorded_slicer_processes().is_empty()
    });

    let marker = fs::read_to_string(&environment.shim_marker).expect("read sentinel shim marker");
    assert!(
        marker.lines().any(|line| line.trim() == "OrcaSlicer"),
        "marker must name the invoked shim: {marker:?}"
    );
    let recorded = environment.recorded_slicer_processes();
    assert_eq!(
        recorded.len(),
        1,
        "one sentinel shim process must be recorded: {recorded:?}"
    );
    assert_eq!(recorded[0].0, child.id(), "recorded PID must match child");
    assert_eq!(recorded[0].1, "OrcaSlicer", "recorded shim name must match");
    assert!(
        process_is_running(recorded[0].0),
        "spawned sentinel shim must stay running until its release file exists"
    );

    kill_process(recorded[0].0, "-KILL");
    child.wait().expect("reap sentinel shim child");
    wait_until("sentinel shim exit", || !process_is_running(recorded[0].0));
    environment.remove_slicer_artifacts();
    assert!(
        !environment.shim_marker.exists(),
        "sentinel marker must be removed"
    );
    assert!(
        !environment.shim_pids.exists(),
        "sentinel PID artifact must be removed"
    );

    drop(environment);

    // `serial` is still held here, so no sibling test in this binary can
    // mutate or observe the environment between restoration and these checks.
    for (variable, value) in saved {
        assert_eq!(
            std::env::var_os(variable),
            value,
            "{variable} must be restored to its pre-guard value"
        );
    }
}

#[test]
fn successful_and_failing_comparisons_ignore_invalid_printer_configuration() {
    let serial = SerialGuard::acquire();
    let case = OfflineCase::new(
        &serial,
        "invalid-printer",
        "[printer]\nbase_url = \"ftp://invalid-printer\"\n",
    );

    let printer = ConfigFile::new(case.config_path().to_path_buf())
        .printer()
        .expect_err("synthetic printer configuration must be deliberately invalid");
    assert!(matches!(printer, Error::InvalidPrinterConfig { .. }));

    case.assert_all_silent(None, "before comparison");

    exercise_successful_and_failing_comparisons(&case.composition);

    case.assert_all_silent(None, "after comparison");
}

#[test]
fn successful_and_failing_comparisons_do_not_construct_printer_client_for_listener() {
    let serial = SerialGuard::acquire();
    let listener = RecordingListener::start();
    let printer_section = format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 100\n",
        listener.url()
    );
    let case = OfflineCase::new(&serial, "listener-printer", &printer_section);

    let printer = ConfigFile::new(case.config_path().to_path_buf())
        .printer()
        .expect("recording listener printer configuration must be valid");
    assert_eq!(printer.base_url(), listener.url());

    case.assert_all_silent(Some(&listener), "before comparison");

    exercise_successful_and_failing_comparisons(&case.composition);

    case.assert_all_silent(Some(&listener), "after comparison");
}

#[test]
fn successful_and_failing_comparisons_make_no_network_attempts() {
    let serial = SerialGuard::acquire();
    let listener = RecordingListener::start();
    let printer_section = format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 100\n",
        listener.url()
    );
    let case = OfflineCase::new(&serial, "network", &printer_section);

    case.assert_all_silent(Some(&listener), "before comparison");

    assert_successful_comparison(&case.composition);
    case.assert_all_silent(Some(&listener), "after successful comparison");

    assert_failing_comparison(&case.composition);
    case.assert_all_silent(Some(&listener), "after failing comparison");

    case.assert_all_silent(Some(&listener), "after comparison settled");
}

#[test]
fn successful_and_failing_comparisons_spawn_no_slicer_process() {
    let serial = SerialGuard::acquire();
    let listener = RecordingListener::start();
    let printer_section = format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 100\n",
        listener.url()
    );
    let case = OfflineCase::new(&serial, "process", &printer_section);
    case.assert_all_silent(Some(&listener), "before comparison");

    exercise_successful_and_failing_comparisons(&case.composition);

    case.assert_all_silent(Some(&listener), "after comparison");
}

#[test]
fn cli_and_mcp_entry_points_ignore_invalid_printer_configuration() {
    let serial = SerialGuard::acquire();
    let case = OfflineCase::new(
        &serial,
        "entry-invalid-printer",
        "[printer]\nbase_url = \"ftp://invalid-printer\"\n",
    );

    let printer = ConfigFile::new(case.config_path().to_path_buf())
        .printer()
        .expect_err("synthetic printer configuration must be deliberately invalid");
    assert!(matches!(printer, Error::InvalidPrinterConfig { .. }));

    case.assert_all_silent(None, "before entry point comparisons");

    assert_successful_entry_points(&case);
    case.assert_all_silent(None, "after successful entry point comparisons");

    assert_failing_entry_points(&case);
    case.assert_all_silent(None, "after failing entry point comparisons");
}

#[test]
fn cli_and_mcp_entry_points_do_not_construct_printer_client_for_listener() {
    let serial = SerialGuard::acquire();
    let listener = RecordingListener::start();
    let printer_section = format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 100\n",
        listener.url()
    );
    let case = OfflineCase::new(&serial, "entry-listener-printer", &printer_section);

    let printer = ConfigFile::new(case.config_path().to_path_buf())
        .printer()
        .expect("recording listener printer configuration must be valid");
    assert_eq!(printer.base_url(), listener.url());

    case.assert_all_silent(Some(&listener), "before entry point comparisons");

    assert_successful_entry_points(&case);
    case.assert_all_silent(Some(&listener), "after successful entry point comparisons");

    assert_failing_entry_points(&case);
    case.assert_all_silent(Some(&listener), "after failing entry point comparisons");
}

#[test]
fn cli_and_mcp_entry_points_make_no_network_attempts() {
    let serial = SerialGuard::acquire();
    let listener = RecordingListener::start();
    let printer_section = format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 100\n",
        listener.url()
    );
    let case = OfflineCase::new(&serial, "entry-network", &printer_section);

    case.assert_all_silent(Some(&listener), "before entry point comparisons");

    assert_successful_entry_points(&case);
    case.assert_all_silent(Some(&listener), "after successful entry point comparisons");

    assert_failing_entry_points(&case);
    case.assert_all_silent(Some(&listener), "after failing entry point comparisons");

    case.assert_all_silent(Some(&listener), "after entry point comparisons settled");
}

#[test]
fn cli_and_mcp_entry_points_spawn_no_slicer_process() {
    let serial = SerialGuard::acquire();
    let listener = RecordingListener::start();
    let printer_section = format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 100\n",
        listener.url()
    );
    let case = OfflineCase::new(&serial, "entry-process", &printer_section);

    case.assert_all_silent(Some(&listener), "before entry point comparisons");

    assert_successful_entry_points(&case);
    case.assert_all_silent(Some(&listener), "after successful entry point comparisons");

    assert_failing_entry_points(&case);
    case.assert_all_silent(Some(&listener), "after failing entry point comparisons");

    assert_comparison_path_has_no_process_launch();
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    DoubleColon,
    Dot,
    OpenParen,
}

fn is_double_colon(token: Option<&Token>) -> bool {
    matches!(token, Some(Token::DoubleColon))
}

fn is_ident(token: Option<&Token>, expected: &str) -> bool {
    matches!(token, Some(Token::Ident(name)) if name.as_str() == expected)
}

fn strip_comments_and_literals(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut stripped = String::with_capacity(source.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'/' {
            index += 2;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            stripped.push(' ');
            continue;
        }

        if bytes[index] == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'*' {
            let mut depth = 1_usize;
            index += 2;
            while index < bytes.len() && depth > 0 {
                if bytes[index] == b'/' && index + 1 < bytes.len() && bytes[index + 1] == b'*' {
                    depth += 1;
                    index += 2;
                } else if bytes[index] == b'*'
                    && index + 1 < bytes.len()
                    && bytes[index + 1] == b'/'
                {
                    depth -= 1;
                    index += 2;
                } else {
                    index += 1;
                }
            }
            stripped.push(' ');
            continue;
        }

        let raw_prefix = if (bytes[index] == b'b' || bytes[index] == b'c')
            && index + 1 < bytes.len()
            && bytes[index + 1] == b'r'
        {
            Some(index + 1)
        } else if bytes[index] == b'r' {
            Some(index)
        } else {
            None
        };
        if let Some(r_index) = raw_prefix {
            let starts_identifier =
                index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'_');
            if !starts_identifier {
                let mut scan = r_index + 1;
                let mut hashes = 0_usize;
                while scan < bytes.len() && bytes[scan] == b'#' {
                    hashes += 1;
                    scan += 1;
                }
                if scan < bytes.len() && bytes[scan] == b'"' {
                    scan += 1;
                    let mut closed = false;
                    while scan < bytes.len() {
                        if bytes[scan] == b'"' {
                            let mut tail = scan + 1;
                            let mut matched = 0_usize;
                            while matched < hashes && tail < bytes.len() && bytes[tail] == b'#' {
                                matched += 1;
                                tail += 1;
                            }
                            if matched == hashes {
                                scan = tail;
                                closed = true;
                                break;
                            }
                        }
                        scan += 1;
                    }
                    index = if closed { scan } else { bytes.len() };
                    stripped.push(' ');
                    continue;
                }
            }
        }

        let quote_index = if bytes[index] == b'"' {
            Some(index)
        } else if (bytes[index] == b'b' || bytes[index] == b'c')
            && index + 1 < bytes.len()
            && bytes[index + 1] == b'"'
        {
            Some(index + 1)
        } else {
            None
        };
        if let Some(quote) = quote_index {
            let mut scan = quote + 1;
            while scan < bytes.len() {
                match bytes[scan] {
                    b'\\' => scan += 2,
                    b'"' => {
                        scan += 1;
                        break;
                    }
                    _ => scan += 1,
                }
            }
            index = scan.min(bytes.len());
            stripped.push(' ');
            continue;
        }

        if bytes[index] == b'\'' && is_char_literal_start(source, index) {
            let mut scan = index + 1;
            if scan < bytes.len() && bytes[scan] == b'\\' {
                while scan < bytes.len() {
                    if bytes[scan] == b'\\' {
                        scan += 2;
                        continue;
                    }
                    if bytes[scan] == b'\'' {
                        scan += 1;
                        break;
                    }
                    scan += 1;
                }
            } else {
                if let Some(ch) = source[scan..].chars().next() {
                    scan += ch.len_utf8();
                }
                if scan < bytes.len() && bytes[scan] == b'\'' {
                    scan += 1;
                }
            }
            index = scan.min(bytes.len());
            stripped.push(' ');
            continue;
        }

        let ch = source[index..].chars().next().expect("non-empty remainder");
        stripped.push(ch);
        index += ch.len_utf8();
    }

    stripped
}

fn is_char_literal_start(source: &str, quote_index: usize) -> bool {
    let bytes = source.as_bytes();
    if quote_index + 1 >= bytes.len() {
        return false;
    }
    if bytes[quote_index + 1] == b'\\' {
        return true;
    }
    let mut chars = source[quote_index + 1..].chars();
    matches!((chars.next(), chars.next()), (Some(_), Some('\'')))
}

fn tokenize_code(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
            {
                index += 1;
            }
            tokens.push(Token::Ident(source[start..index].to_string()));
            continue;
        }
        if byte == b':' && index + 1 < bytes.len() && bytes[index + 1] == b':' {
            tokens.push(Token::DoubleColon);
            index += 2;
            continue;
        }
        if byte == b'.' {
            tokens.push(Token::Dot);
            index += 1;
            continue;
        }
        if byte == b'(' {
            tokens.push(Token::OpenParen);
            index += 1;
            continue;
        }
        index += 1;
    }

    tokens
}

fn detect_process_launch(tokens: &[Token]) -> Option<&'static str> {
    for index in 0..tokens.len() {
        let Some(Token::Ident(name)) = tokens.get(index) else {
            continue;
        };
        match name.as_str() {
            "std"
                if is_double_colon(tokens.get(index + 1))
                    && is_ident(tokens.get(index + 2), "process")
                    && is_double_colon(tokens.get(index + 3))
                    && is_ident(tokens.get(index + 4), "Command") =>
            {
                return Some("std::process::Command");
            }
            "process"
                if is_double_colon(tokens.get(index + 1))
                    && is_ident(tokens.get(index + 2), "Command") =>
            {
                return Some("process::Command");
            }
            "Command"
                if is_double_colon(tokens.get(index + 1))
                    && is_ident(tokens.get(index + 2), "new") =>
            {
                return Some("Command::new");
            }
            "tokio"
                if is_double_colon(tokens.get(index + 1))
                    && is_ident(tokens.get(index + 2), "process") =>
            {
                return Some("tokio::process");
            }
            "posix_spawn" => return Some("posix_spawn"),
            "libc" if is_double_colon(tokens.get(index + 1)) => {
                if let Some(Token::Ident(function)) = tokens.get(index + 2) {
                    if function == "fork" {
                        return Some("libc::fork");
                    }
                    if function == "system" {
                        return Some("libc::system");
                    }
                    if function.starts_with("exec") {
                        return Some("libc::exec");
                    }
                }
            }
            "popen" => return Some("popen"),
            "execve" => return Some("execve"),
            "execvp" => return Some("execvp"),
            "CommandExt" => return Some("CommandExt"),
            "fork" if matches!(tokens.get(index + 1), Some(Token::OpenParen)) => {
                return Some("fork(");
            }
            "spawn"
                if index > 0
                    && matches!(tokens.get(index - 1), Some(Token::Dot))
                    && matches!(tokens.get(index + 1), Some(Token::OpenParen)) =>
            {
                return Some(".spawn(");
            }
            _ => {}
        }
    }

    None
}

fn process_launch_construct(source: &str) -> Option<&'static str> {
    let stripped = strip_comments_and_literals(source);
    let tokens = tokenize_code(&stripped);
    detect_process_launch(&tokens)
}

fn collect_rust_files(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("read source directory") {
        let entry = entry.expect("read source entry");
        let path = entry.path();
        if entry.file_type().expect("read source entry type").is_dir() {
            collect_rust_files(&path, files);
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs") {
            files.push(path);
        }
    }
}

fn comparison_source_files(src_dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_rust_files(src_dir, &mut files);
    files.sort();
    files
}

fn find_process_launch(files: &[PathBuf]) -> Option<(PathBuf, &'static str)> {
    for file in files {
        let contents = fs::read_to_string(file).expect("read comparison path source file");
        if let Some(construct) = process_launch_construct(&contents) {
            return Some((file.clone(), construct));
        }
    }
    None
}

#[test]
fn static_process_launch_check_ignores_threads_comments_and_strings() {
    let _serial = SerialGuard::acquire();
    let safe = [
        "std::thread::spawn(|| {});",
        "thread::spawn(run);",
        "// Command::new(\"OrcaSlicer\")",
        "let text = \"Command::new\";",
        "let raw = r#\"std::process::Command\"#;",
        "let ch = '(';",
        "let lifetime: &'static str = \".spawn(\";",
    ];
    for source in safe {
        assert_eq!(
            process_launch_construct(source),
            None,
            "unexpected process-launch match in {source:?}"
        );
    }

    let unsafe_cases = [
        ("Command::new(\"sh\")", "Command::new"),
        (
            "std::process::Command::new(\"sh\")",
            "std::process::Command",
        ),
        ("use std::process::Command;", "std::process::Command"),
        ("tokio::process::Command::new(\"sh\")", "tokio::process"),
        ("libc::posix_spawn(p, ...)", "posix_spawn"),
        ("libc::fork()", "libc::fork"),
        ("libc::execve(path, ...)", "libc::exec"),
        ("libc::system(cmd)", "libc::system"),
        ("popen(\"sh\")", "popen"),
        ("execve(path, ...)", "execve"),
        ("execvp(file, ...)", "execvp"),
        ("use std::os::unix::process::CommandExt;", "CommandExt"),
        ("fork()", "fork("),
        ("child.spawn()", ".spawn("),
    ];
    for (source, expected) in unsafe_cases {
        assert_eq!(
            process_launch_construct(source),
            Some(expected),
            "missing process-launch match in {source:?}"
        );
    }
}

fn assert_comparison_path_has_no_process_launch() {
    let source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = comparison_source_files(&source_dir);
    assert!(
        !files.is_empty(),
        "comparison path modules must be present under {}",
        source_dir.display()
    );

    let relative_files: Vec<PathBuf> = files
        .iter()
        .map(|file| {
            file.strip_prefix(&source_dir)
                .expect("source file must be under src")
                .to_path_buf()
        })
        .collect();
    for required in REQUIRED_COMPARISON_PATH_MODULES {
        assert!(
            relative_files
                .iter()
                .any(|file| file == Path::new(required)),
            "comparison path module {required} must be scanned; scanned: {relative_files:?}"
        );
    }
    if let Some((file, construct)) = find_process_launch(&files) {
        let relative = file.strip_prefix(&source_dir).unwrap_or(&file);
        panic!(
            "{} contains process-launch construct {construct:?} in the comparison path",
            relative.display()
        );
    }
}

#[test]
fn comparison_path_modules_contain_no_process_launch_call() {
    let _serial = SerialGuard::acquire();
    assert_comparison_path_has_no_process_launch();
}

#[test]
fn static_check_rejects_process_launch_in_any_comparison_path_module() {
    let _serial = SerialGuard::acquire();
    let dir = TempDir::new("comparison-offline", "static-scope");
    let src_dir = dir.path().join("src");
    fs::create_dir_all(&src_dir).expect("create synthetic source directory");

    for module in REQUIRED_COMPARISON_PATH_MODULES {
        fs::write(src_dir.join(module), "pub fn safe() {}\n").expect("write safe module");
    }
    // Safe clap enum variants and tokio's blocking pool helper are not
    // process launches and must not produce false positives in any module.
    fs::write(
        src_dir.join("cli.rs"),
        "enum Command { Status, Profiles, Serve }\npub fn dispatch() { let _ = Command::Status; }\n",
    )
    .expect("write safe cli module");
    fs::write(
        src_dir.join("mcp.rs"),
        "fn blocking() { let _ = tokio::task::spawn_blocking(|| {}); }\n",
    )
    .expect("write safe mcp module");

    let files = comparison_source_files(&src_dir);
    assert!(
        find_process_launch(&files).is_none(),
        "safe comparison path modules must not match"
    );

    let constructs = [
        (
            "let _ = std::process::Command::new(\"sh\");",
            "std::process::Command",
        ),
        ("unsafe { let _ = libc::fork(); }", "libc::fork"),
        (
            "unsafe { let _ = libc::posix_spawn(std::ptr::null(), std::ptr::null()); }",
            "posix_spawn",
        ),
    ];
    let mut modules: Vec<String> = REQUIRED_COMPARISON_PATH_MODULES
        .iter()
        .map(|module| module.to_string())
        .collect();
    modules.push("comparison/extra.rs".to_string());
    let nested_dir = src_dir.join("comparison");
    fs::create_dir_all(&nested_dir).expect("create nested comparison module directory");
    fs::write(nested_dir.join("extra.rs"), "pub fn safe() {}\n")
        .expect("write safe nested comparison module");

    for module in &modules {
        let path = src_dir.join(module);
        let original = fs::read_to_string(&path).expect("read safe module");
        for (construct, expected) in constructs {
            fs::write(&path, format!("pub fn injected() {{ {construct} }}\n"))
                .expect("write injected module");
            let files = comparison_source_files(&src_dir);
            let (found, detected) = find_process_launch(&files).unwrap_or_else(|| {
                panic!("process launch in comparison path module {module} was not detected")
            });
            assert_eq!(
                found, path,
                "detected process launch must come from injected module {module}"
            );
            assert_eq!(
                detected, expected,
                "detected construct name must be reported for {module}"
            );
        }
        fs::write(&path, &original).expect("restore safe module");
    }

    assert!(
        find_process_launch(&comparison_source_files(&src_dir)).is_none(),
        "restored safe modules must not match"
    );

    // The real source scan still finds zero process-launch calls with the CLI
    // and MCP modules included.
    assert_comparison_path_has_no_process_launch();
}
