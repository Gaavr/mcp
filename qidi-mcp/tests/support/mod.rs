#![allow(dead_code)]

//! Shared test support: a recording mock Moonraker server.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use qidi_mcp::model::Readiness;

/// Klipper states exposed by the mock server fixtures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KlipperState {
    Ready,
    Starting,
    Disconnected,
}

impl KlipperState {
    /// Value of `klippy_state` in Moonraker's `/server/info` response.
    pub fn klippy_state(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Starting => "startup",
            Self::Disconnected => "disconnected",
        }
    }

    /// Expected readiness for this state.
    pub fn readiness(self) -> Readiness {
        match self {
            Self::Ready => Readiness::Ready,
            Self::Starting => Readiness::Starting,
            Self::Disconnected => Readiness::Disconnected,
        }
    }
}

/// One HTTP request observed by the mock server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
}

/// Moonraker routes the read-only status client may call.
pub const ALLOWED_ROUTES: [&str; 3] = [
    "/server/info",
    "/printer/objects/list",
    "/printer/objects/query",
];

impl RecordedRequest {
    pub fn is_telemetry(&self) -> bool {
        self.path.starts_with("/printer/objects/")
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Return a description of every read-only policy violation in this request.
    pub fn read_only_violations(&self, expected_host: &str) -> Vec<String> {
        let mut violations = Vec::new();

        if self.method != "GET" {
            violations.push(format!(
                "{} {} is a write; only GET is allowed",
                self.method, self.path
            ));
        }

        let route = match self.path.split_once("://") {
            Some((_scheme, rest)) => {
                let authority = rest.split('/').next().unwrap_or(rest);
                if !authority.eq_ignore_ascii_case(expected_host) {
                    violations.push(format!(
                        "absolute request target {} redirects to another host",
                        self.path
                    ));
                }
                match rest.find('/') {
                    Some(index) => &rest[index..],
                    None => "/",
                }
            }
            None if self.path.starts_with("//") => {
                let rest = &self.path[2..];
                let authority = rest.split('/').next().unwrap_or(rest);
                if !authority.eq_ignore_ascii_case(expected_host) {
                    violations.push(format!(
                        "scheme-relative request target {} targets another host",
                        self.path
                    ));
                }
                match rest.find('/') {
                    Some(index) => &rest[index..],
                    None => "/",
                }
            }
            None => self.path.as_str(),
        };
        let route = route.split('?').next().unwrap_or(route);

        if route.to_ascii_lowercase().contains("upload") {
            violations.push(format!("{} is an upload route", route));
        } else if !ALLOWED_ROUTES.contains(&route) {
            violations.push(format!("{} is not an allowed read-only route", route));
        }

        match self.header("host") {
            Some(host) if host.eq_ignore_ascii_case(expected_host) => {}
            Some(host) => violations.push(format!(
                "request host {host} redirected to another host (expected {expected_host})"
            )),
            None => violations.push(format!("request has no Host header for {expected_host}")),
        }

        violations
    }
}

/// Assert every recorded request is a GET to an allowed route on `expected_host`.
///
/// Writes, uploads, unknown routes and requests addressed to another host fail
/// the calling test.
pub fn assert_read_only_requests(requests: &[RecordedRequest], expected_host: &str) {
    let violations: Vec<String> = requests
        .iter()
        .flat_map(|request| request.read_only_violations(expected_host))
        .collect();
    assert!(
        violations.is_empty(),
        "non-read-only request(s) recorded: {}",
        violations.join("; ")
    );
}

type Log = Arc<Mutex<Vec<RecordedRequest>>>;

/// Local HTTP mock of a Moonraker server that records every request.
pub struct MockServer {
    addr: SocketAddr,
    state: KlipperState,
    log: Log,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    pub fn start(state: KlipperState) -> Self {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .expect("bind mock server to an ephemeral port");
        let addr = listener.local_addr().expect("mock server address");
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let thread_log = Arc::clone(&log);
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_shutdown.load(Ordering::SeqCst) {
                    break;
                }
                match stream {
                    Ok(stream) => handle_connection(stream, state, &thread_log),
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            state,
            log,
            shutdown,
            handle: Some(handle),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn state(&self) -> KlipperState {
        self.state
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.log.lock().expect("lock request log").clone()
    }

    pub fn host(&self) -> String {
        self.addr.to_string()
    }

    /// Assert this server only observed read-only GET requests to it.
    pub fn assert_read_only(&self) {
        assert_read_only_requests(&self.requests(), &self.host());
    }

    pub fn clear_requests(&self) {
        self.log.lock().expect("lock request log").clear();
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        // Wake the blocking accept call so the thread can observe shutdown.
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn prepare_stream(stream: &TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
}

fn read_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 512];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return None,
        }
    }

    let request = String::from_utf8_lossy(&buffer);
    let mut lines = request.lines();
    let line = lines.next()?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let headers = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();

    Some(RecordedRequest {
        method,
        path,
        headers,
    })
}

fn handle_connection(mut stream: TcpStream, state: KlipperState, log: &Log) {
    prepare_stream(&stream);
    let Some(recorded) = read_request(&mut stream) else {
        return;
    };
    let method = recorded.method.clone();
    let path = recorded.path.clone();
    log.lock().expect("lock request log").push(recorded);

    let route = path.split('?').next().unwrap_or_default();
    let (status, body) = response_for(method.as_str(), route, state);
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn response_for(method: &str, route: &str, state: KlipperState) -> (&'static str, String) {
    if method != "GET" {
        return (
            "405 Method Not Allowed",
            r#"{"error":{"code":405,"message":"only GET is supported"}}"#.to_string(),
        );
    }

    match route {
        "/server/info" => ("200 OK", server_info(state)),
        "/printer/objects/list" if state == KlipperState::Ready => (
            "200 OK",
            r#"{"result":{"objects":["print_stats","virtual_sdcard","extruder","heater_bed"]}}"#
                .to_string(),
        ),
        "/printer/objects/query" if state == KlipperState::Ready => (
            "200 OK",
            r#"{"result":{"status":{"print_stats":{"state":"standby"},"virtual_sdcard":{"progress":0.0,"is_active":false},"extruder":{"temperature":210.0,"target":0.0},"heater_bed":{"temperature":60.0,"target":0.0}}}}"#
                .to_string(),
        ),
        "/printer/objects/list" | "/printer/objects/query" => (
            "503 Service Unavailable",
            r#"{"error":{"code":503,"message":"Klipper is not ready"}}"#.to_string(),
        ),
        _ => (
            "404 Not Found",
            r#"{"error":{"code":404,"message":"unknown route"}}"#.to_string(),
        ),
    }
}

fn server_info(state: KlipperState) -> String {
    format!(
        r#"{{"result":{{"klippy_connected":{},"klippy_state":"{}","warnings":[],"failed_components":[]}}}}"#,
        state == KlipperState::Ready,
        state.klippy_state()
    )
}

/// Minimal HTTP GET client for exercising the local mock server.
pub fn http_get(base_url: &str, path: &str) -> (u16, String) {
    let addr = base_url
        .strip_prefix("http://")
        .expect("mock server base URL uses http");
    let mut stream = TcpStream::connect(addr).expect("connect to mock server");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set read timeout");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .expect("send request to mock server");

    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("read mock server response");
    let status = response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .expect("parse HTTP status code");
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, body)
}

/// One response produced by a [`ScriptedServer`].
#[derive(Debug, Clone)]
pub struct ScriptedResponse {
    pub status: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub delay: Duration,
}

impl ScriptedResponse {
    pub fn json(status: &str, body: impl Into<String>) -> Self {
        Self {
            status: status.to_string(),
            headers: Vec::new(),
            body: body.into(),
            delay: Duration::ZERO,
        }
    }

    pub fn redirect(location: impl Into<String>) -> Self {
        Self {
            status: "302 Found".to_string(),
            headers: vec![("Location".to_string(), location.into())],
            body: String::new(),
            delay: Duration::ZERO,
        }
    }

    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

/// Local HTTP server whose responses are scripted per test.
pub struct ScriptedServer {
    addr: SocketAddr,
    log: Log,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ScriptedServer {
    pub fn start<F>(handler: F) -> Self
    where
        F: Fn(&RecordedRequest) -> ScriptedResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .expect("bind scripted server to an ephemeral port");
        let addr = listener.local_addr().expect("scripted server address");
        let log: Log = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));

        let thread_log = Arc::clone(&log);
        let thread_shutdown = Arc::clone(&shutdown);
        let handler = Arc::new(handler);
        let thread_handler = Arc::clone(&handler);
        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_shutdown.load(Ordering::SeqCst) {
                    break;
                }
                match stream {
                    Ok(stream) => {
                        let connection_log = Arc::clone(&thread_log);
                        let connection_handler = Arc::clone(&thread_handler);
                        thread::spawn(move || {
                            handle_scripted_connection(
                                stream,
                                &connection_log,
                                &*connection_handler,
                            );
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            log,
            shutdown,
            handle: Some(handle),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.log.lock().expect("lock request log").clone()
    }

    pub fn host(&self) -> String {
        self.addr.to_string()
    }

    /// Assert this server only observed read-only GET requests to it.
    pub fn assert_read_only(&self) {
        assert_read_only_requests(&self.requests(), &self.host());
    }
}

impl Drop for ScriptedServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_scripted_connection<F>(mut stream: TcpStream, log: &Log, handler: &F)
where
    F: Fn(&RecordedRequest) -> ScriptedResponse,
{
    prepare_stream(&stream);
    let Some(recorded) = read_request(&mut stream) else {
        return;
    };
    let response = handler(&recorded);
    log.lock().expect("lock request log").push(recorded);

    if !response.delay.is_zero() {
        thread::sleep(response.delay);
    }

    let mut head = format!(
        "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response.status,
        response.body.len()
    );
    if !response
        .headers
        .iter()
        .any(|(key, _)| key.eq_ignore_ascii_case("content-type"))
    {
        head.push_str("Content-Type: application/json\r\n");
    }
    for (key, value) in &response.headers {
        head.push_str(&format!("{key}: {value}\r\n"));
    }
    head.push_str("\r\n");
    head.push_str(&response.body);

    let _ = stream.write_all(head.as_bytes());
    let _ = stream.flush();
}

/// Temporary TOML configuration directory removed on drop.
pub struct TempConfig {
    path: PathBuf,
    dir: PathBuf,
}

impl TempConfig {
    pub fn new(contents: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("qidi-mcp-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp config dir");
        let path = dir.join("config.toml");
        fs::write(&path, contents).expect("write temp config");
        Self { path, dir }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempConfig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
