use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use qidi_mcp::config::ConfigFile;
use qidi_mcp::model::Error;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("qidi-mcp-config-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn write_config(&self, contents: &str) -> PathBuf {
        let path = self.path.join("config.toml");
        fs::write(&path, contents).expect("write config");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn assert_sorted_file_exists(path: &Path) {
    assert!(path.is_file(), "expected file at {}", path.display());
}

#[test]
fn loads_valid_printer_and_profile_configuration() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "http://printer.local:7125/"
api_key = "secret-token"
timeout_ms = 1500

[profiles]
qidi_studio_roots = ["/tmp/qidi-studio", "/tmp/qidi-studio-extra"]
orca_slicer_roots = ["/tmp/orca-slicer"]
"#,
    );
    assert_sorted_file_exists(&config_path);

    let loaded = ConfigFile::new(&config_path).load();
    let printer = loaded.printer.expect("valid printer config");
    assert_eq!(printer.base_url(), "http://printer.local:7125");
    assert_eq!(printer.api_key(), Some("secret-token"));
    assert_eq!(printer.timeout(), Duration::from_millis(1500));

    let profiles = loaded.profiles.expect("valid profiles config");
    assert_eq!(
        profiles.qidi_studio_roots(),
        &[
            PathBuf::from("/tmp/qidi-studio"),
            PathBuf::from("/tmp/qidi-studio-extra")
        ]
    );
    assert_eq!(
        profiles.orca_slicer_roots(),
        &[PathBuf::from("/tmp/orca-slicer")]
    );
}

#[test]
fn invalid_printer_settings_leave_profiles_usable() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "ftp://printer.local"
api_key = "printer-secret"

[profiles]
orca_slicer_roots = ["/tmp/orca-slicer"]
"#,
    );
    let config = ConfigFile::new(&config_path);

    let loaded = config.load();
    let printer_error = loaded.printer.expect_err("printer should be rejected");
    assert_eq!(printer_error.kind(), "invalid_printer_config");
    assert!(!printer_error.to_string().contains("printer-secret"));

    let profiles = loaded.profiles.expect("profiles should remain usable");
    assert_eq!(
        profiles.orca_slicer_roots(),
        &[PathBuf::from("/tmp/orca-slicer")]
    );

    assert!(config.printer().is_err());
    assert!(config.profiles().is_ok());
}

#[test]
fn invalid_profile_settings_leave_printer_usable() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "http://printer.local:7125"

[profiles]
qidi_studio_roots = ["relative/path"]
"#,
    );
    let config = ConfigFile::new(&config_path);

    let loaded = config.load();
    let profiles_error = loaded.profiles.expect_err("profiles should be rejected");
    assert_eq!(profiles_error.kind(), "invalid_profile_config");
    assert!(!profiles_error.to_string().contains("relative/path"));

    let printer = loaded.printer.expect("printer should remain usable");
    assert_eq!(printer.base_url(), "http://printer.local:7125");
    assert_eq!(printer.timeout(), Duration::from_millis(5000));

    assert!(config.printer().is_ok());
    assert!(config.profiles().is_err());
}

#[test]
fn unknown_profile_fields_do_not_break_printer_settings() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "https://printer.example"

[profiles]
orca_slicer_root = ["/tmp/orca-slicer"]
"#,
    );
    let loaded = ConfigFile::new(&config_path).load();

    assert!(loaded.printer.is_ok());
    let error = loaded
        .profiles
        .expect_err("unknown field should be rejected");
    assert_eq!(error.kind(), "invalid_profile_config");
}

#[test]
fn malformed_toml_is_reported_without_leaking_secrets() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
api_key = "unterminated-sentinel
"#,
    );
    let loaded = ConfigFile::new(&config_path).load();

    let printer_error = loaded.printer.expect_err("malformed TOML should fail");
    let profiles_error = loaded.profiles.expect_err("malformed TOML should fail");
    assert_eq!(printer_error.kind(), "config_read");
    assert_eq!(profiles_error.kind(), "config_read");
    assert!(!printer_error.to_string().contains("unterminated-sentinel"));
    assert!(!profiles_error.to_string().contains("unterminated-sentinel"));
}

#[test]
fn url_credentials_are_rejected_without_leaking_them() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "http://user:url-secret@printer.local"

[profiles]
orca_slicer_roots = ["/tmp/orca-slicer"]
"#,
    );
    let loaded = ConfigFile::new(&config_path).load();

    let error = loaded.printer.expect_err("credentials should be rejected");
    assert_eq!(error.kind(), "invalid_printer_config");
    assert!(!error.to_string().contains("url-secret"));
    assert!(!error.to_string().contains("user"));
    assert!(loaded.profiles.is_ok());
}

#[test]
fn debug_output_redacts_api_key() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "http://printer.local"
api_key = "debug-secret"
"#,
    );
    let printer = ConfigFile::new(&config_path)
        .printer()
        .expect("valid printer config");

    let debug = format!("{printer:?}");
    assert!(!debug.contains("debug-secret"));
    assert!(debug.contains("<redacted>"));
}

#[test]
fn missing_sections_keep_services_independent() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[profiles]
qidi_studio_roots = ["/tmp/qidi-studio"]
"#,
    );
    let loaded = ConfigFile::new(&config_path).load();

    let printer_error = loaded.printer.expect_err("printer section is required");
    assert_eq!(printer_error.kind(), "invalid_printer_config");
    let profiles = loaded.profiles.expect("profiles do not require printer");
    assert_eq!(
        profiles.qidi_studio_roots(),
        &[PathBuf::from("/tmp/qidi-studio")]
    );
}

#[test]
fn missing_profiles_section_defaults_to_no_explicit_roots() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "http://printer.local"
"#,
    );
    let loaded = ConfigFile::new(&config_path).load();

    assert!(loaded.printer.is_ok());
    let profiles = loaded.profiles.expect("profiles section is optional");
    assert!(profiles.qidi_studio_roots().is_empty());
    assert!(profiles.orca_slicer_roots().is_empty());
}

#[test]
fn invalid_timeout_is_rejected() {
    let dir = TempDir::new();
    let config_path = dir.write_config(
        r#"
[printer]
base_url = "http://printer.local"
timeout_ms = 0
"#,
    );
    let error = ConfigFile::new(&config_path)
        .printer()
        .expect_err("zero timeout should be rejected");
    assert_eq!(error.kind(), "invalid_printer_config");
    assert!(matches!(error, Error::InvalidPrinterConfig { .. }));
}
