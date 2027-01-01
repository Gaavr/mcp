//! Offline and privacy boundary tests for the doctor service.
//!
//! Synthetic temporary configurations place sentinel tokens in the
//! configuration path, `api_key`, absolute profile root paths, raw TOML and a
//! `base_url` that points at a local recording listening socket. The doctor
//! service has no renderer, so these tests assert privacy on typed report
//! values, JSON serialization, diagnostics and service errors only; text and
//! rendered-JSON output privacy belongs to the CLI tests.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use qidi_mcp::config::ConfigFile;
use qidi_mcp::doctor::{DoctorReport, DoctorSection, DoctorStatus, diagnose};
use support::{TempDir, assert_no_side_effects};

const PATH_SENTINEL: &str = "sentinel-config-path-91b3e7";
const API_KEY_SENTINEL: &str = "sentinel-api-key-d4c20a";
const ROOT_QIDI_SENTINEL: &str = "sentinel-qidi-root-5e8f1d";
const ROOT_ORCA_SENTINEL: &str = "sentinel-orca-root-7a2c64";
const RAW_TOML_SENTINEL: &str = "sentinel-raw-toml-c3f9a1";
const URL_PATH_SENTINEL: &str = "sentinel-base-url-8d6b42";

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    DoubleColon,
    Dot,
    OpenParen,
    Bang,
}

fn is_double_colon(token: Option<&Token>) -> bool {
    matches!(token, Some(Token::DoubleColon))
}

fn is_dot(token: Option<&Token>) -> bool {
    matches!(token, Some(Token::Dot))
}

fn is_open_paren(token: Option<&Token>) -> bool {
    matches!(token, Some(Token::OpenParen))
}

fn is_bang(token: Option<&Token>) -> bool {
    matches!(token, Some(Token::Bang))
}

fn is_ident(token: Option<&Token>, expected: &str) -> bool {
    matches!(token, Some(Token::Ident(name)) if name == expected)
}

fn ident_name(token: Option<&Token>) -> Option<&str> {
    match token {
        Some(Token::Ident(name)) => Some(name.as_str()),
        _ => None,
    }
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
        if byte == b'!' {
            tokens.push(Token::Bang);
            index += 1;
            continue;
        }
        index += 1;
    }

    tokens
}

const NETWORK_TYPES: [&str; 8] = [
    "reqwest",
    "hyper",
    "ureq",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "SocketAddr",
    "ToSocketAddrs",
];

const PRINTER_CLIENT_TYPES: [&str; 11] = [
    "Moonraker",
    "MoonrakerClient",
    "PrinterClient",
    "PrinterClientFactory",
    "PrinterStatusObserver",
    "PrinterCollaborators",
    "Composition",
    "Services",
    "RootEnvironment",
    "PrinterStatus",
    "Readiness",
];

const FORBIDDEN_CRATE_MODULES: [&str; 10] = [
    "moonraker",
    "services",
    "profiles",
    "roots",
    "qidi",
    "orca",
    "index",
    "comparison",
    "mcp",
    "cli",
];

const WRITE_FS_FUNCTIONS: [&str; 14] = [
    "write",
    "write_all",
    "create_dir",
    "create_dir_all",
    "remove_file",
    "remove_dir",
    "remove_dir_all",
    "rename",
    "copy",
    "hard_link",
    "soft_link",
    "symlink",
    "set_permissions",
    "set_len",
];

const WRITE_METHODS: [&str; 5] = [
    "write",
    "write_all",
    "write_fmt",
    "write_vectored",
    "write_str",
];

fn detect_forbidden(tokens: &[Token]) -> Option<(&'static str, String)> {
    for index in 0..tokens.len() {
        let Some(Token::Ident(name)) = tokens.get(index) else {
            continue;
        };
        let name_str = name.as_str();

        if NETWORK_TYPES.contains(&name_str) {
            return Some(("network", name_str.to_string()));
        }
        if is_ident(tokens.get(index), "std")
            && is_double_colon(tokens.get(index + 1))
            && is_ident(tokens.get(index + 2), "net")
        {
            return Some(("network", "std::net".to_string()));
        }
        if is_ident(tokens.get(index), "net") && is_double_colon(tokens.get(index + 1)) {
            return Some(("network", "net::".to_string()));
        }
        if name_str == "connect"
            && is_dot(tokens.get(index.wrapping_sub(1)))
            && is_open_paren(tokens.get(index + 1))
        {
            return Some(("network", ".connect(".to_string()));
        }

        if PRINTER_CLIENT_TYPES.contains(&name_str) {
            return Some(("printer-client", name_str.to_string()));
        }
        if is_ident(tokens.get(index), "crate")
            && is_double_colon(tokens.get(index + 1))
            && let Some(module) = ident_name(tokens.get(index + 2))
            && FORBIDDEN_CRATE_MODULES.contains(&module)
        {
            return Some(("printer-client", format!("crate::{module}")));
        }
        if name_str == "observe"
            && is_dot(tokens.get(index.wrapping_sub(1)))
            && is_open_paren(tokens.get(index + 1))
        {
            return Some(("printer-client", ".observe(".to_string()));
        }

        if name_str == "std"
            && is_double_colon(tokens.get(index + 1))
            && is_ident(tokens.get(index + 2), "process")
            && is_double_colon(tokens.get(index + 3))
            && is_ident(tokens.get(index + 4), "Command")
        {
            return Some(("process-launch", "std::process::Command".to_string()));
        }
        if name_str == "process"
            && is_double_colon(tokens.get(index + 1))
            && is_ident(tokens.get(index + 2), "Command")
        {
            return Some(("process-launch", "process::Command".to_string()));
        }
        if name_str == "Command"
            && is_double_colon(tokens.get(index + 1))
            && is_ident(tokens.get(index + 2), "new")
        {
            return Some(("process-launch", "Command::new".to_string()));
        }
        if name_str == "tokio"
            && is_double_colon(tokens.get(index + 1))
            && is_ident(tokens.get(index + 2), "process")
        {
            return Some(("process-launch", "tokio::process".to_string()));
        }
        if matches!(
            name_str,
            "posix_spawn" | "popen" | "execve" | "execvp" | "CommandExt"
        ) {
            return Some(("process-launch", name_str.to_string()));
        }
        if name_str == "libc"
            && is_double_colon(tokens.get(index + 1))
            && let Some(function) = ident_name(tokens.get(index + 2))
        {
            if function == "fork" {
                return Some(("process-launch", "libc::fork".to_string()));
            }
            if function == "system" {
                return Some(("process-launch", "libc::system".to_string()));
            }
            if function.starts_with("exec") {
                return Some(("process-launch", "libc::exec".to_string()));
            }
        }
        if name_str == "fork" && is_open_paren(tokens.get(index + 1)) {
            return Some(("process-launch", "fork(".to_string()));
        }
        if name_str == "spawn"
            && is_dot(tokens.get(index.wrapping_sub(1)))
            && is_open_paren(tokens.get(index + 1))
        {
            return Some(("process-launch", ".spawn(".to_string()));
        }

        if name_str == "fs"
            && is_double_colon(tokens.get(index + 1))
            && let Some(function) = ident_name(tokens.get(index + 2))
            && WRITE_FS_FUNCTIONS.contains(&function)
        {
            return Some(("file-write", format!("fs::{function}")));
        }
        if name_str == "File"
            && is_double_colon(tokens.get(index + 1))
            && let Some(function) = ident_name(tokens.get(index + 2))
            && matches!(function, "create" | "create_new" | "options")
        {
            return Some(("file-write", format!("File::{function}")));
        }
        if matches!(name_str, "OpenOptions" | "tempfile" | "NamedTempFile") {
            return Some(("file-write", name_str.to_string()));
        }
        if name_str == "io"
            && is_double_colon(tokens.get(index + 1))
            && is_ident(tokens.get(index + 2), "Write")
        {
            return Some(("file-write", "io::Write".to_string()));
        }
        if WRITE_METHODS.contains(&name_str)
            && is_dot(tokens.get(index.wrapping_sub(1)))
            && is_open_paren(tokens.get(index + 1))
        {
            return Some(("file-write", format!(".{name_str}(")));
        }
        if matches!(name_str, "write" | "writeln") && is_bang(tokens.get(index + 1)) {
            return Some(("file-write", format!("{name_str}!")));
        }
    }

    None
}

fn forbidden_construct(source: &str) -> Option<(&'static str, String)> {
    let stripped = strip_comments_and_literals(source);
    let tokens = tokenize_code(&stripped);
    detect_forbidden(&tokens)
}

const DOCTOR_IMPLEMENTATION_MODULES: [&str; 2] = ["doctor.rs", "config.rs"];

#[test]
fn static_detector_recognizes_forbidden_constructs() {
    let safe = [
        "std::thread::spawn(|| {});",
        "let _ = fs::read_to_string(path);",
        "let _ = ConfigFile::new(path).load();",
        "// let _ = fs::write(path, contents);",
        "/* std::net::TcpStream::connect(addr); */",
        "let text = \"std::process::Command::new\";",
        "let raw = r#\"fs::write(path, contents)\"#;",
        "let ch = '(';",
        "let lifetime: &'static str = \".spawn(\";",
    ];
    for source in safe {
        assert_eq!(
            forbidden_construct(source),
            None,
            "unexpected forbidden construct in {source:?}"
        );
    }

    let unsafe_cases = [
        ("std::net::TcpStream::connect(addr)", "network"),
        ("let _ = reqwest::blocking::Client::new();", "network"),
        ("let _ = client.connect(addr);", "network"),
        ("let _ = MoonrakerClient::new();", "printer-client"),
        ("use std::process::Command;", "process-launch"),
        ("std::process::Command::new(\"sh\")", "process-launch"),
        ("child.spawn()", "process-launch"),
        ("let _ = fs::write(path, contents);", "file-write"),
        ("use std::fs::create_dir_all;", "file-write"),
        ("let _ = File::create(path);", "file-write"),
        ("let _ = OpenOptions::new();", "file-write"),
        ("out.write_all(bytes)", "file-write"),
        ("write!(out, \"x\")", "file-write"),
    ];
    for (source, expected_category) in unsafe_cases {
        let (category, construct) = forbidden_construct(source)
            .unwrap_or_else(|| panic!("missing forbidden construct in {source:?}"));
        assert_eq!(
            category, expected_category,
            "wrong category for {source:?}: detected {construct:?}"
        );
    }
}

#[test]
fn doctor_implementation_modules_have_no_network_printer_process_or_write_calls() {
    let source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for module in DOCTOR_IMPLEMENTATION_MODULES {
        let path = source_dir.join(module);
        let contents = fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("doctor implementation module {module} must be readable"));
        assert!(
            !contents.trim().is_empty(),
            "doctor implementation module {module} must not be empty"
        );
        if let Some((category, construct)) = forbidden_construct(&contents) {
            panic!(
                "doctor implementation module {module} contains {category} construct {construct:?}"
            );
        }
    }

    let doctor_source =
        fs::read_to_string(source_dir.join("doctor.rs")).expect("read doctor module");
    assert!(doctor_source.contains("pub fn diagnose"));
    assert!(doctor_source.contains("ConfigFile::new"));
}

struct Fixture {
    temp: TempDir,
    listener: RecordingListener,
    config_path: PathBuf,
    qidi_root: PathBuf,
    orca_root: PathBuf,
    base_url: String,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let temp = TempDir::new("doctor-privacy", &format!("{label}-{PATH_SENTINEL}"));
        let config_path = temp.path().join(format!("{PATH_SENTINEL}.toml"));
        let qidi_root = temp.path().join(format!("{ROOT_QIDI_SENTINEL}-root"));
        let orca_root = temp.path().join(format!("{ROOT_ORCA_SENTINEL}-root"));
        fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
        fs::create_dir_all(&orca_root).expect("create synthetic orca root");
        fs::write(
            qidi_root.join("profile-marker.json"),
            format!("{{\"sentinel\":\"{RAW_TOML_SENTINEL}\"}}"),
        )
        .expect("write synthetic qidi root marker");
        fs::write(
            orca_root.join("profile-marker.json"),
            format!("{{\"sentinel\":\"{RAW_TOML_SENTINEL}\"}}"),
        )
        .expect("write synthetic orca root marker");

        let listener = RecordingListener::start();
        let base_url = format!("{}/{URL_PATH_SENTINEL}", listener.url());

        Self {
            temp,
            listener,
            config_path,
            qidi_root,
            orca_root,
            base_url,
        }
    }

    fn write_config(&self, contents: &str) {
        fs::write(&self.config_path, contents).expect("write synthetic configuration");
    }

    fn forbidden(&self) -> Vec<String> {
        vec![
            PATH_SENTINEL.to_string(),
            API_KEY_SENTINEL.to_string(),
            ROOT_QIDI_SENTINEL.to_string(),
            ROOT_ORCA_SENTINEL.to_string(),
            RAW_TOML_SENTINEL.to_string(),
            URL_PATH_SENTINEL.to_string(),
            self.config_path.display().to_string(),
            self.qidi_root.display().to_string(),
            self.orca_root.display().to_string(),
            self.base_url.clone(),
            self.listener.url(),
            self.listener.addr().to_string(),
        ]
    }
}

fn collect_snapshot(root: &Path, dir: &Path, snapshot: &mut BTreeMap<PathBuf, Vec<u8>>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("read snapshot directory")
        .map(|entry| entry.expect("snapshot directory entry").path())
        .collect();
    entries.sort();
    for entry in entries {
        if entry.is_dir() {
            collect_snapshot(root, &entry, snapshot);
        } else {
            let relative = entry
                .strip_prefix(root)
                .expect("snapshot entry is inside root")
                .to_path_buf();
            let bytes = fs::read(&entry).expect("read snapshot file");
            snapshot.insert(relative, bytes);
        }
    }
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut snapshot = BTreeMap::new();
    collect_snapshot(root, root, &mut snapshot);
    snapshot
}

fn report_texts(report: &DoctorReport) -> Vec<String> {
    let mut texts = vec![
        format!("{report:?}"),
        serde_json::to_string(report).expect("serialize compact report"),
        serde_json::to_string_pretty(report).expect("serialize pretty report"),
    ];
    for section in [&report.sections.printer, &report.sections.profiles] {
        texts.push(format!("{:?}", section.status));
        if let Some(kind) = &section.error_kind {
            texts.push(kind.clone());
        }
        if let Some(message) = &section.message {
            texts.push(message.clone());
        }
    }
    texts
}

fn service_error_texts(config_path: &Path) -> Vec<String> {
    let loaded = ConfigFile::new(config_path).load();
    let mut texts = Vec::new();
    for error in [loaded.printer.err(), loaded.profiles.err()]
        .into_iter()
        .flatten()
    {
        texts.push(error.kind().to_string());
        texts.push(error.message().to_string());
        texts.push(error.to_string());
        texts.push(format!("{error:?}"));
    }
    texts
}

fn assert_private(text: &str, forbidden: &[String], context: &str) {
    for token in forbidden {
        assert!(
            !text.contains(token.as_str()),
            "{context} leaked forbidden token {token:?} in {text:?}"
        );
    }
}

fn diagnose_checked(fixture: &Fixture, expected: &DoctorReport, context: &str) -> DoctorReport {
    let forbidden = fixture.forbidden();
    let before = snapshot_tree(fixture.temp.path());

    let report = diagnose(&fixture.config_path);
    let error_texts = service_error_texts(&fixture.config_path);

    let after = snapshot_tree(fixture.temp.path());
    assert_eq!(
        before, after,
        "{context}: configuration snapshot must be byte-identical"
    );
    assert_eq!(&report, expected, "{context}: typed report mismatch");

    for text in report_texts(&report) {
        assert_private(&text, &forbidden, context);
    }
    for text in &error_texts {
        assert_private(text, &forbidden, context);
    }

    fixture.listener.assert_silent(context);
    report
}

#[test]
fn successful_doctor_diagnostics_are_private_and_accept_zero_connections() {
    let fixture = Fixture::new("success");
    fixture.write_config(&format!(
        "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\n\n# {RAW_TOML_SENTINEL}\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        fixture.base_url,
        fixture.qidi_root.display(),
        fixture.orca_root.display(),
    ));

    let report = diagnose_checked(
        &fixture,
        &DoctorReport::new(DoctorSection::ok(), DoctorSection::ok()),
        "successful doctor diagnostics",
    );
    assert_eq!(report.status, DoctorStatus::Ok);
    assert_eq!(report.sections.printer.error_kind, None);
    assert_eq!(report.sections.printer.message, None);
    assert_eq!(report.sections.profiles.error_kind, None);
    assert_eq!(report.sections.profiles.message, None);
}

#[test]
fn invalid_printer_diagnostics_are_private_and_accept_zero_connections() {
    let fixture = Fixture::new("invalid-printer");
    fixture.write_config(&format!(
        "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\nunknown_field = \"{RAW_TOML_SENTINEL}\"\n\n[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        fixture.base_url,
        fixture.qidi_root.display(),
        fixture.orca_root.display(),
    ));

    diagnose_checked(
        &fixture,
        &DoctorReport::new(
            DoctorSection::error(
                "invalid_printer_config",
                "printer configuration has invalid or unknown fields",
            ),
            DoctorSection::ok(),
        ),
        "invalid printer doctor diagnostics",
    );
}

#[test]
fn invalid_profiles_diagnostics_are_private_and_accept_zero_connections() {
    let fixture = Fixture::new("invalid-profiles");
    fixture.write_config(&format!(
        "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\n\n# {RAW_TOML_SENTINEL}\n[profiles]\nqidi_studio_roots = [\"relative/{ROOT_QIDI_SENTINEL}\"]\norca_slicer_roots = [\"{}\"]\n",
        fixture.base_url,
        fixture.orca_root.display(),
    ));

    diagnose_checked(
        &fixture,
        &DoctorReport::new(
            DoctorSection::ok(),
            DoctorSection::error(
                "invalid_profile_config",
                "profiles.qidi_studio_roots entries must be non-empty absolute paths",
            ),
        ),
        "invalid profiles doctor diagnostics",
    );
}

#[test]
fn malformed_toml_diagnostics_are_private_and_accept_zero_connections() {
    let fixture = Fixture::new("malformed");
    fixture.write_config(&format!(
        "[printer]\nbase_url = \"{}\"\napi_key = \"{API_KEY_SENTINEL}\"\nraw_sentinel = \"{RAW_TOML_SENTINEL}\"\n[profiles\nqidi_studio_roots = [\"{}\"]\n",
        fixture.base_url,
        fixture.qidi_root.display(),
    ));

    let expected = DoctorSection::error("config_read", "configuration file is not valid TOML");
    diagnose_checked(
        &fixture,
        &DoctorReport::new(expected.clone(), expected),
        "malformed TOML doctor diagnostics",
    );
}

#[test]
fn missing_file_diagnostics_are_private_and_accept_zero_connections() {
    let fixture = Fixture::new("missing");
    assert!(!fixture.config_path.exists());

    let expected = DoctorSection::error("config_read", "could not read configuration file");
    diagnose_checked(
        &fixture,
        &DoctorReport::new(expected.clone(), expected),
        "missing configuration doctor diagnostics",
    );
}
