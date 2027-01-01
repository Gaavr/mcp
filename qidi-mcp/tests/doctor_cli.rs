//! In-process and CLI binary tests for `qidic doctor`.
//!
//! All configurations are synthetic temporary files. No printer, network
//! listener, slicer or real profile root is used.

mod support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use qidi_mcp::cli::{DoctorInput, OutputFormat, doctor_entry};
use qidi_mcp::doctor::{DoctorReport, DoctorSection, DoctorStatus};
use serde_json::{Value, json};
use support::TempDir;

const VALID_CONFIG: &str = "\
[printer]
base_url = \"http://printer.local:7125\"

[profiles]
qidi_studio_roots = [\"/synthetic/qidi-studio\"]
orca_slicer_roots = [\"/synthetic/orca-slicer\"]
";

const MISSING_PRINTER_CONFIG: &str = "\
[profiles]
qidi_studio_roots = [\"/synthetic/qidi-studio\"]
";

const INVALID_PRINTER_CONFIG: &str = "\
[printer]
base_url = \"ftp://printer.local\"

[profiles]
qidi_studio_roots = [\"/synthetic/qidi-studio\"]
";

const INVALID_PROFILES_CONFIG: &str = "\
[printer]
base_url = \"http://printer.local:7125\"

[profiles]
qidi_studio_roots = [\"relative/path\"]
";

const ABSENT_PROFILES_CONFIG: &str = "\
[printer]
base_url = \"http://printer.local:7125\"
";

const MALFORMED_CONFIG: &str = "\
[printer]
api_key = \"unterminated-sentinel
";

fn ok_json() -> Value {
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
}

fn error_json(printer: (&str, &str), profiles: (&str, &str)) -> Value {
    let section = |data: (&str, &str)| {
        json!({
            "status": "error",
            "error_kind": data.0,
            "message": data.1
        })
    };
    json!({
        "status": "error",
        "sections": {
            "printer": section(printer),
            "profiles": section(profiles)
        }
    })
}

fn ok_section() -> Value {
    json!({
        "status": "ok",
        "error_kind": null,
        "message": null
    })
}

fn error_section(kind: &str, message: &str) -> Value {
    json!({
        "status": "error",
        "error_kind": kind,
        "message": message
    })
}

fn config_dir(contents: &str) -> (TempDir, PathBuf) {
    let dir = TempDir::new("doctor-cli", "config");
    let path = dir.path().join("config.toml");
    fs::write(&path, contents).expect("write synthetic config");
    (dir, path)
}

fn run_in_process(config_path: &Path, format: OutputFormat) -> (ExitCode, String, String) {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exit = doctor_entry(
        &DoctorInput {
            config_path: config_path.to_path_buf(),
            format,
        },
        &mut stdout,
        &mut stderr,
    );
    (
        exit,
        String::from_utf8(stdout).expect("utf-8 stdout"),
        String::from_utf8(stderr).expect("utf-8 stderr"),
    )
}

fn run_cli(args: &[&str]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_qidic"));
    command.args(args);
    command.env_remove("QIDIC_CONFIG");
    command.output().expect("run qidic")
}

fn run_cli_with_config(config_path: &Path, extra: &[&str]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_qidic"));
    command.arg("doctor");
    command.args(extra);
    command.arg("--config").arg(config_path);
    command.env_remove("QIDIC_CONFIG");
    command.output().expect("run qidic doctor")
}

fn stdout_string(output: &std::process::Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("utf-8 stdout")
}

#[test]
fn in_process_default_text_report_for_valid_configuration() {
    let (_dir, path) = config_dir(VALID_CONFIG);

    let (exit, stdout, stderr) = run_in_process(&path, OutputFormat::Text);

    assert_eq!(exit, ExitCode::SUCCESS);
    assert_eq!(stdout, "Status: ok\nPrinter: ok\nProfiles: ok\n");
    assert!(stderr.is_empty());
}

#[test]
fn in_process_json_report_matches_fixed_contract() {
    let (_dir, path) = config_dir(VALID_CONFIG);

    let (exit, stdout, stderr) = run_in_process(&path, OutputFormat::Json);

    assert_eq!(exit, ExitCode::SUCCESS);
    assert!(stderr.is_empty());
    assert!(stdout.ends_with("}\n"));
    let value: Value = serde_json::from_str(&stdout).expect("doctor JSON");
    assert_eq!(value, ok_json());
    let decoded: DoctorReport = serde_json::from_str(&stdout).expect("decode report");
    assert_eq!(decoded.status, DoctorStatus::Ok);
    let expected = DoctorReport::new(DoctorSection::ok(), DoctorSection::ok());
    assert_eq!(
        stdout,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&expected).expect("pretty expected")
        )
    );
}

#[test]
fn in_process_missing_file_reports_config_read_and_exits_one() {
    let dir = TempDir::new("doctor-cli", "missing");
    let path = dir.path().join("missing-sentinel.toml");

    let (exit, text, stderr) = run_in_process(&path, OutputFormat::Text);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    assert_eq!(
        text,
        "Status: error\nPrinter: error [config_read]: could not read configuration file\nProfiles: error [config_read]: could not read configuration file\n"
    );
    assert!(!text.contains("missing-sentinel"));

    let (exit, json, stderr) = run_in_process(&path, OutputFormat::Json);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_str(&json).expect("doctor JSON");
    assert_eq!(
        value,
        error_json(
            ("config_read", "could not read configuration file"),
            ("config_read", "could not read configuration file"),
        )
    );
    assert!(!json.contains("missing-sentinel"));
}

#[test]
fn in_process_unreadable_file_reports_config_read() {
    let dir = TempDir::new("doctor-cli", "unreadable");
    let path = dir.path().join("unreadable.toml");
    fs::create_dir(&path).expect("create directory at config path");

    let (exit, text, stderr) = run_in_process(&path, OutputFormat::Text);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    assert_eq!(
        text,
        "Status: error\nPrinter: error [config_read]: could not read configuration file\nProfiles: error [config_read]: could not read configuration file\n"
    );
}

#[test]
fn in_process_malformed_toml_reports_config_read() {
    let sentinel = "raw-toml-sentinel-4c1f";
    let (_dir, path) = config_dir(&format!("[printer]\napi_key = \"{sentinel}\n"));

    let (exit, text, stderr) = run_in_process(&path, OutputFormat::Text);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    assert_eq!(
        text,
        "Status: error\nPrinter: error [config_read]: configuration file is not valid TOML\nProfiles: error [config_read]: configuration file is not valid TOML\n"
    );
    assert!(!text.contains(sentinel));

    let (exit, json, stderr) = run_in_process(&path, OutputFormat::Json);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_str(&json).expect("doctor JSON");
    assert_eq!(
        value,
        error_json(
            ("config_read", "configuration file is not valid TOML"),
            ("config_read", "configuration file is not valid TOML"),
        )
    );
    assert!(!json.contains(sentinel));
}

#[test]
fn in_process_invalid_printer_leaves_profiles_ok() {
    let (_dir, path) = config_dir(INVALID_PRINTER_CONFIG);

    let (exit, text, stderr) = run_in_process(&path, OutputFormat::Text);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    assert_eq!(
        text,
        "Status: error\nPrinter: error [invalid_printer_config]: printer.base_url must use http or https\nProfiles: ok\n"
    );

    let (exit, json, stderr) = run_in_process(&path, OutputFormat::Json);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_str(&json).expect("doctor JSON");
    assert_eq!(
        value,
        json!({
            "status": "error",
            "sections": {
                "printer": error_section(
                    "invalid_printer_config",
                    "printer.base_url must use http or https"
                ),
                "profiles": ok_section()
            }
        })
    );
}

#[test]
fn in_process_invalid_profiles_leaves_printer_ok() {
    let (_dir, path) = config_dir(INVALID_PROFILES_CONFIG);

    let (exit, text, stderr) = run_in_process(&path, OutputFormat::Text);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    assert_eq!(
        text,
        "Status: error\nPrinter: ok\nProfiles: error [invalid_profile_config]: profiles.qidi_studio_roots entries must be non-empty absolute paths\n"
    );

    let (exit, json, stderr) = run_in_process(&path, OutputFormat::Json);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_str(&json).expect("doctor JSON");
    assert_eq!(
        value,
        json!({
            "status": "error",
            "sections": {
                "printer": ok_section(),
                "profiles": error_section(
                    "invalid_profile_config",
                    "profiles.qidi_studio_roots entries must be non-empty absolute paths"
                )
            }
        })
    );
}

#[test]
fn in_process_missing_printer_section_reports_invalid_printer_config() {
    let (_dir, path) = config_dir(MISSING_PRINTER_CONFIG);

    let (exit, text, stderr) = run_in_process(&path, OutputFormat::Text);
    assert_eq!(exit, ExitCode::from(1));
    assert!(stderr.is_empty());
    assert_eq!(
        text,
        "Status: error\nPrinter: error [invalid_printer_config]: missing [printer] section\nProfiles: ok\n"
    );
}

#[test]
fn in_process_absent_profiles_section_reports_ok() {
    let (_dir, path) = config_dir(ABSENT_PROFILES_CONFIG);

    let (exit, text, stderr) = run_in_process(&path, OutputFormat::Text);
    assert_eq!(exit, ExitCode::SUCCESS);
    assert_eq!(text, "Status: ok\nPrinter: ok\nProfiles: ok\n");
    assert!(stderr.is_empty());

    let (exit, json, stderr) = run_in_process(&path, OutputFormat::Json);
    assert_eq!(exit, ExitCode::SUCCESS);
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_str(&json).expect("doctor JSON");
    assert_eq!(value, ok_json());
}

#[test]
fn in_process_accepts_typed_input_by_value() {
    let (_dir, path) = config_dir(VALID_CONFIG);

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exit = doctor_entry(
        DoctorInput {
            config_path: path,
            format: OutputFormat::Json,
        },
        &mut stdout,
        &mut stderr,
    );

    assert_eq!(exit, ExitCode::SUCCESS);
    assert!(stderr.is_empty());
    let value: Value = serde_json::from_slice(&stdout).expect("doctor JSON");
    assert_eq!(value, ok_json());
}

#[test]
fn in_process_text_and_json_omit_paths_and_secrets() {
    let sentinel_path = "sentinel-config-dir-7bd1";
    let api_key = "fakekey0";
    let base_url = "http://sentinel-printer-host-6d9e.local:7125";
    let qidi_root = "/synthetic/sentinel-qidi-root-3ab7";
    let orca_root = "/synthetic/sentinel-orca-root-9c4d";
    let raw = "sentinel-raw-toml-comment-5e8a";

    let dir = TempDir::new("doctor-cli", sentinel_path);
    let path = dir.path().join("sentinel-config-file.toml");
    fs::write(
        &path,
        format!(
            "[printer]\nbase_url = \"{base_url}\"\napi_key = \"{api_key}\"\n\n# {raw}\n[profiles]\nqidi_studio_roots = [\"{qidi_root}\"]\norca_slicer_roots = [\"{orca_root}\"]\n"
        ),
    )
    .expect("write synthetic config");

    let sentinels = [
        sentinel_path,
        api_key,
        base_url,
        qidi_root,
        orca_root,
        raw,
        "sentinel-config-file.toml",
    ];

    for format in [OutputFormat::Text, OutputFormat::Json] {
        let (exit, stdout, stderr) = run_in_process(&path, format);
        assert_eq!(exit, ExitCode::SUCCESS);
        assert!(stderr.is_empty());
        for sentinel in sentinels {
            assert!(!stdout.contains(sentinel), "stdout leaked {sentinel}");
            assert!(!stderr.contains(sentinel), "stderr leaked {sentinel}");
        }
    }

    let invalid_dir = TempDir::new("doctor-cli", sentinel_path);
    let invalid_path = invalid_dir.path().join("sentinel-invalid-file.toml");
    fs::write(
        &invalid_path,
        format!(
            "[printer]\nbase_url = \"ftp://{base_url}\"\napi_key = \"{api_key}\"\n\n[profiles]\nqidi_studio_roots = [\"relative/{qidi_root}\"]\n"
        ),
    )
    .expect("write invalid synthetic config");

    for format in [OutputFormat::Text, OutputFormat::Json] {
        let (exit, stdout, stderr) = run_in_process(&invalid_path, format);
        assert_eq!(exit, ExitCode::from(1));
        assert!(stderr.is_empty());
        for sentinel in sentinels {
            assert!(!stdout.contains(sentinel), "stdout leaked {sentinel}");
            assert!(!stderr.contains(sentinel), "stderr leaked {sentinel}");
        }
    }
}

struct FailingWriter;

impl Write for FailingWriter {
    fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("synthetic write failure"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::other("synthetic flush failure"))
    }
}

#[test]
fn in_process_write_failure_reports_internal_error_without_report() {
    let (_dir, path) = config_dir(VALID_CONFIG);

    for format in [OutputFormat::Text, OutputFormat::Json] {
        let mut stdout = FailingWriter;
        let mut stderr = Vec::new();
        let exit = doctor_entry(
            &DoctorInput {
                config_path: path.clone(),
                format,
            },
            &mut stdout,
            &mut stderr,
        );

        assert_eq!(exit, ExitCode::from(1));
        let stderr = String::from_utf8(stderr).expect("utf-8 stderr");
        assert!(stderr.starts_with("Error [internal]: "), "stderr: {stderr}");
        assert_log_absent(&stderr);
    }
}

fn assert_log_absent(stderr: &str) {
    assert!(!stderr.contains("Status:"));
    assert!(!stderr.contains("\"sections\""));
}

#[test]
fn cli_default_text_report_succeeds_with_empty_stderr() {
    let (_dir, path) = config_dir(VALID_CONFIG);

    let output = run_cli_with_config(&path, &[]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout_string(&output),
        "Status: ok\nPrinter: ok\nProfiles: ok\n"
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn cli_format_text_matches_default_text() {
    let (_dir, path) = config_dir(VALID_CONFIG);

    let default = run_cli_with_config(&path, &[]);
    let formatted = run_cli_with_config(&path, &["--format", "text"]);

    assert_eq!(default.status.code(), Some(0));
    assert_eq!(formatted.status.code(), Some(0));
    assert_eq!(default.stdout, formatted.stdout);
    assert!(default.stderr.is_empty());
    assert!(formatted.stderr.is_empty());
}

#[test]
fn cli_json_flag_and_format_json_match_fixed_contract() {
    let (_dir, path) = config_dir(VALID_CONFIG);

    let json_flag = run_cli_with_config(&path, &["--json"]);
    let format_json = run_cli_with_config(&path, &["--format", "json"]);

    assert_eq!(json_flag.status.code(), Some(0));
    assert_eq!(format_json.status.code(), Some(0));
    assert_eq!(json_flag.stdout, format_json.stdout);
    assert!(json_flag.stderr.is_empty());
    assert!(format_json.stderr.is_empty());

    let stdout = stdout_string(&json_flag);
    let value: Value = serde_json::from_str(&stdout).expect("doctor JSON");
    assert_eq!(value, ok_json());
    assert_eq!(object_keys(&value), ["sections", "status"]);
    let sections = value["sections"].as_object().expect("sections object");
    assert_eq!(object_keys(&value["sections"]), ["printer", "profiles"]);
    assert_eq!(sections.len(), 2);
    for key in ["printer", "profiles"] {
        assert_eq!(
            object_keys(&value["sections"][key]),
            ["error_kind", "message", "status"]
        );
    }
}

fn object_keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn cli_missing_config_prints_complete_report_and_exits_one() {
    let dir = TempDir::new("doctor-cli", "cli-missing");
    let path = dir.path().join("missing-cli-sentinel.toml");

    let text = run_cli_with_config(&path, &[]);
    assert_eq!(text.status.code(), Some(1));
    assert!(text.stderr.is_empty());
    let stdout = stdout_string(&text);
    assert_eq!(
        stdout,
        "Status: error\nPrinter: error [config_read]: could not read configuration file\nProfiles: error [config_read]: could not read configuration file\n"
    );
    assert!(!stdout.contains("missing-cli-sentinel"));

    let json = run_cli_with_config(&path, &["--json"]);
    assert_eq!(json.status.code(), Some(1));
    assert!(json.stderr.is_empty());
    let value: Value = serde_json::from_str(&stdout_string(&json)).expect("doctor JSON output");
    assert_eq!(
        value,
        error_json(
            ("config_read", "could not read configuration file"),
            ("config_read", "could not read configuration file"),
        )
    );
}

#[test]
fn cli_error_cases_print_reports_to_stdout_with_exit_one() {
    let cases = [
        (
            "malformed",
            MALFORMED_CONFIG,
            error_json(
                ("config_read", "configuration file is not valid TOML"),
                ("config_read", "configuration file is not valid TOML"),
            ),
            "Status: error\nPrinter: error [config_read]: configuration file is not valid TOML\nProfiles: error [config_read]: configuration file is not valid TOML\n",
        ),
        (
            "invalid-printer",
            INVALID_PRINTER_CONFIG,
            json!({
                "status": "error",
                "sections": {
                    "printer": error_section(
                        "invalid_printer_config",
                        "printer.base_url must use http or https"
                    ),
                    "profiles": ok_section()
                }
            }),
            "Status: error\nPrinter: error [invalid_printer_config]: printer.base_url must use http or https\nProfiles: ok\n",
        ),
        (
            "invalid-profiles",
            INVALID_PROFILES_CONFIG,
            json!({
                "status": "error",
                "sections": {
                    "printer": ok_section(),
                    "profiles": error_section(
                        "invalid_profile_config",
                        "profiles.qidi_studio_roots entries must be non-empty absolute paths"
                    )
                }
            }),
            "Status: error\nPrinter: ok\nProfiles: error [invalid_profile_config]: profiles.qidi_studio_roots entries must be non-empty absolute paths\n",
        ),
        (
            "missing-printer",
            MISSING_PRINTER_CONFIG,
            json!({
                "status": "error",
                "sections": {
                    "printer": error_section(
                        "invalid_printer_config",
                        "missing [printer] section"
                    ),
                    "profiles": ok_section()
                }
            }),
            "Status: error\nPrinter: error [invalid_printer_config]: missing [printer] section\nProfiles: ok\n",
        ),
    ];

    for (label, contents, expected_json, expected_text) in cases {
        let (_dir, path) = config_dir(contents);

        let text = run_cli_with_config(&path, &["--format", "text"]);
        assert_eq!(text.status.code(), Some(1), "{label} text exit");
        assert!(text.stderr.is_empty(), "{label} text stderr");
        assert_eq!(stdout_string(&text), expected_text, "{label} text output");

        let json = run_cli_with_config(&path, &["--format", "json"]);
        assert_eq!(json.status.code(), Some(1), "{label} json exit");
        assert!(json.stderr.is_empty(), "{label} json stderr");
        let value: Value = serde_json::from_str(&stdout_string(&json)).expect("doctor JSON output");
        assert_eq!(value, expected_json, "{label} json output");
    }
}

#[test]
fn cli_absent_profiles_section_exits_zero() {
    let (_dir, path) = config_dir(ABSENT_PROFILES_CONFIG);

    let output = run_cli_with_config(&path, &["--json"]);

    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let value: Value = serde_json::from_str(&stdout_string(&output)).expect("doctor JSON");
    assert_eq!(value, ok_json());
}

#[test]
fn cli_omits_sentinels_from_stdout_and_stderr() {
    let sentinel_dir = "sentinel-cli-path-2d6f";
    let api_key = "sentinel-cli-api-key-8a31";
    let raw = "sentinel-cli-raw-9c17";
    let dir = TempDir::new("doctor-cli", sentinel_dir);
    let config_path = dir.path().join("sentinel-cli-config.toml");
    fs::write(
        &config_path,
        format!(
            "[printer]\nbase_url = \"http://sentinel-cli-host-4e0b.local:7125\"\napi_key = \"{api_key}\"\n\n# {raw}\n[profiles]\nqidi_studio_roots = [\"/synthetic/sentinel-cli-root-7b22\"]\n"
        ),
    )
    .expect("write synthetic config");

    let sentinels = [
        sentinel_dir,
        "sentinel-cli-config.toml",
        api_key,
        "sentinel-cli-host-4e0b",
        raw,
        "sentinel-cli-root-7b22",
    ];

    for args in [
        vec![],
        vec!["--format", "text"],
        vec!["--json"],
        vec!["--format", "json"],
    ] {
        let output = run_cli_with_config(&config_path, &args);
        assert_eq!(output.status.code(), Some(0), "args: {args:?}");
        assert!(output.stderr.is_empty());
        let stdout = stdout_string(&output);
        for sentinel in sentinels {
            assert!(!stdout.contains(sentinel), "stdout leaked {sentinel}");
        }
    }

    let malformed = dir.path().join("sentinel-malformed-config.toml");
    fs::write(&malformed, format!("[printer]\napi_key = \"{api_key}\n"))
        .expect("write malformed synthetic config");
    let output = run_cli_with_config(&malformed, &["--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let stdout = stdout_string(&output);
    assert!(!stdout.contains(api_key));
    assert!(!stdout.contains(sentinel_dir));
    assert!(!stdout.contains("sentinel-malformed-config.toml"));
}

#[test]
fn cli_config_path_resolution_uses_config_then_environment_then_default() {
    let dir = TempDir::new("doctor-cli", "resolution");
    let workdir = dir.path().join("work");
    fs::create_dir_all(&workdir).expect("create working directory");

    let explicit = dir.path().join("explicit.toml");
    fs::write(&explicit, INVALID_PRINTER_CONFIG).expect("write explicit config");
    let env_config = dir.path().join("env-config.toml");
    fs::write(&env_config, INVALID_PROFILES_CONFIG).expect("write env config");
    let default = workdir.join("qidic.toml");
    fs::write(&default, VALID_CONFIG).expect("write default config");

    // Default: ./qidic.toml in the working directory.
    let by_default = Command::new(env!("CARGO_BIN_EXE_qidic"))
        .arg("doctor")
        .current_dir(&workdir)
        .env_remove("QIDIC_CONFIG")
        .output()
        .expect("run qidic doctor with default config");
    assert_eq!(by_default.status.code(), Some(0));
    assert!(by_default.stderr.is_empty());
    assert_eq!(
        stdout_string(&by_default),
        "Status: ok\nPrinter: ok\nProfiles: ok\n"
    );

    // Non-empty QIDIC_CONFIG overrides ./qidic.toml.
    let by_env = Command::new(env!("CARGO_BIN_EXE_qidic"))
        .arg("doctor")
        .current_dir(&workdir)
        .env("QIDIC_CONFIG", &env_config)
        .output()
        .expect("run qidic doctor with QIDIC_CONFIG");
    assert_eq!(by_env.status.code(), Some(1));
    assert!(by_env.stderr.is_empty());
    assert_eq!(
        stdout_string(&by_env),
        "Status: error\nPrinter: ok\nProfiles: error [invalid_profile_config]: profiles.qidi_studio_roots entries must be non-empty absolute paths\n"
    );

    // Empty QIDIC_CONFIG falls back to ./qidic.toml.
    let by_empty_env = Command::new(env!("CARGO_BIN_EXE_qidic"))
        .arg("doctor")
        .current_dir(&workdir)
        .env("QIDIC_CONFIG", "")
        .output()
        .expect("run qidic doctor with empty QIDIC_CONFIG");
    assert_eq!(by_empty_env.status.code(), Some(0));
    assert!(by_empty_env.stderr.is_empty());
    assert_eq!(
        stdout_string(&by_empty_env),
        "Status: ok\nPrinter: ok\nProfiles: ok\n"
    );

    // --config overrides QIDIC_CONFIG and ./qidic.toml.
    let by_flag = Command::new(env!("CARGO_BIN_EXE_qidic"))
        .args(["doctor", "--config"])
        .arg(&explicit)
        .current_dir(&workdir)
        .env("QIDIC_CONFIG", &env_config)
        .output()
        .expect("run qidic doctor with --config");
    assert_eq!(by_flag.status.code(), Some(1));
    assert!(by_flag.stderr.is_empty());
    assert_eq!(
        stdout_string(&by_flag),
        "Status: error\nPrinter: error [invalid_printer_config]: printer.base_url must use http or https\nProfiles: ok\n"
    );
}

#[test]
fn cli_doctor_help_lists_flags() {
    let output = run_cli(&["doctor", "--help"]);

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = stdout_string(&output);
    assert!(stdout.contains("--config"));
    assert!(stdout.contains("--format"));
    assert!(stdout.contains("--json"));
    assert!(stdout.contains("text"));
    assert!(stdout.contains("json"));
}

#[test]
fn report_typed_values_match_cli_contract_for_sections() {
    let section = DoctorSection::error("config_read", "could not read configuration file");
    assert!(!section.is_ok());
    let report = DoctorReport::new(section.clone(), section);
    assert_eq!(report.status, DoctorStatus::Error);
}
