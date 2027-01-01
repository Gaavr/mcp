//! Documentation contract tests for `qidic doctor`.
//!
//! These tests run only the built `qidic` binary with synthetic temporary
//! files and synthetic environment directories. They never invoke a repository
//! verification command.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

fn read_doc(relative: &str) -> String {
    fs::read_to_string(repo_path(relative)).unwrap_or_else(|error| {
        panic!("read documentation file {relative}: {error}");
    })
}

fn qidic() -> Command {
    Command::new(env!("CARGO_BIN_EXE_qidic"))
}

fn canonical_prose(text: &str) -> String {
    let mut normalized = String::new();
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            if pending_space && !normalized.is_empty() {
                normalized.push(' ');
            }
            normalized.push(character.to_ascii_lowercase());
            pending_space = false;
        } else {
            pending_space = true;
        }
    }
    normalized
}

fn assert_prose_contains(document: &str, document_name: &str, needle: &str) {
    let document = canonical_prose(document);
    let needle = canonical_prose(needle);
    assert!(
        document.contains(&needle),
        "{document_name} missing prose contract {needle:?}"
    );
}

fn fenced_blocks(document: &str, language: &str) -> Vec<String> {
    let marker = format!("```{language}\n");
    let mut blocks = Vec::new();
    let mut remaining = document;
    while let Some(start) = remaining.find(&marker) {
        let after = &remaining[start + marker.len()..];
        let Some(end) = after.find("\n```") else {
            panic!("unterminated {language} block in documentation");
        };
        blocks.push(after[..end].to_string());
        remaining = &after[end + 4..];
    }
    blocks
}

fn documented_doctor_config(document: &str) -> String {
    fenced_blocks(document, "toml")
        .into_iter()
        .find(|block| block.contains("base_url = ") && block.contains("/synthetic/qidi-studio"))
        .expect("documented synthetic doctor configuration block")
}

fn documented_doctor_text(document: &str, prefix: &str) -> String {
    fenced_blocks(document, "text")
        .into_iter()
        .find(|block| block.starts_with(prefix))
        .unwrap_or_else(|| panic!("documented doctor text block starting with {prefix:?}"))
}

fn documented_doctor_json(document: &str) -> String {
    fenced_blocks(document, "json")
        .into_iter()
        .find(|block| {
            serde_json::from_str::<serde_json::Value>(block)
                .map(|value| value.get("status").is_some() && value.get("sections").is_some())
                .unwrap_or(false)
        })
        .expect("documented doctor JSON output block")
}

fn sorted_object_keys(value: &serde_json::Value, context: &str) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .unwrap_or_else(|| panic!("{context} must be a JSON object"))
        .keys()
        .cloned()
        .collect();
    keys.sort_unstable();
    keys
}

fn assert_fixed_doctor_json_contract(value: &serde_json::Value) {
    assert_eq!(
        sorted_object_keys(value, "doctor report"),
        ["sections", "status"]
    );
    let sections = value.get("sections").expect("doctor report sections field");
    assert_eq!(
        sorted_object_keys(sections, "doctor sections"),
        ["printer", "profiles"]
    );
    for name in ["printer", "profiles"] {
        let section = sections.get(name).expect("doctor section field");
        assert_eq!(
            sorted_object_keys(section, name),
            ["error_kind", "message", "status"]
        );
        assert!(
            section
                .get("status")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|status| status == "ok" || status == "error")
        );
        assert!(section.get("error_kind").is_some());
        assert!(section.get("message").is_some());
    }
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "qidi-mcp-doctor-docs-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary doctor documentation directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_doctor(dir: &TempDir, config_path: &Path, extra_args: &[&str]) -> Output {
    let home = dir.path().join("synthetic-home");
    let xdg_config_home = dir.path().join("synthetic-xdg-config");
    fs::create_dir_all(&home).expect("create synthetic home");
    fs::create_dir_all(&xdg_config_home).expect("create synthetic xdg config home");

    qidic()
        .arg("doctor")
        .args(extra_args)
        .arg("--config")
        .arg(config_path)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &xdg_config_home)
        .env_remove("QIDIC_CONFIG")
        .output()
        .expect("run qidic doctor")
}

fn assert_no_sentinels(text: &str, sentinels: &[String], context: &str) {
    for sentinel in sentinels {
        assert!(
            !text.contains(sentinel.as_str()),
            "{context} leaked forbidden sentinel {sentinel:?} in {text:?}"
        );
    }
}

#[test]
fn documented_doctor_synthetic_example_matches_cli_text_and_json_output() {
    let doctor_doc = read_doc("docs/doctor.md");
    let documented_config = documented_doctor_config(&doctor_doc);
    assert!(
        documented_config.contains("synthetic-example-key"),
        "documented example must use a synthetic API key"
    );
    let documented_text = documented_doctor_text(&doctor_doc, "Status: ok");
    let documented_json = documented_doctor_json(&doctor_doc);

    let dir = TempDir::new("success");
    let config_path = dir.path().join("synthetic-config.toml");
    fs::write(&config_path, &documented_config).expect("write synthetic doctor configuration");

    let sentinels = vec![
        config_path.display().to_string(),
        "synthetic-config.toml".to_string(),
        "synthetic-example-key".to_string(),
        "192.0.2.10".to_string(),
        "/synthetic/qidi-studio".to_string(),
        "/synthetic/orca-slicer".to_string(),
    ];

    let default_output = run_doctor(&dir, &config_path, &[]);
    assert_eq!(default_output.status.code(), Some(0));
    assert!(default_output.stderr.is_empty());
    let default_stdout = String::from_utf8(default_output.stdout).expect("UTF-8 doctor text");
    assert_eq!(
        default_stdout,
        format!("{documented_text}\n"),
        "CLI text output diverged from docs/doctor.md"
    );
    assert_no_sentinels(&default_stdout, &sentinels, "text output");

    let format_text_output = run_doctor(&dir, &config_path, &["--format", "text"]);
    assert_eq!(format_text_output.status.code(), Some(0));
    assert!(format_text_output.stderr.is_empty());
    assert_eq!(format_text_output.stdout, default_stdout.as_bytes());

    let json_output = run_doctor(&dir, &config_path, &["--json"]);
    assert_eq!(json_output.status.code(), Some(0));
    assert!(json_output.stderr.is_empty());
    let json_stdout = String::from_utf8(json_output.stdout.clone()).expect("UTF-8 doctor JSON");
    assert_eq!(
        json_stdout,
        format!("{documented_json}\n"),
        "CLI JSON output diverged from docs/doctor.md"
    );
    assert_no_sentinels(&json_stdout, &sentinels, "JSON output");

    let parsed: serde_json::Value =
        serde_json::from_str(&json_stdout).expect("parse documented doctor JSON output");
    assert_fixed_doctor_json_contract(&parsed);
    assert_eq!(parsed["status"], "ok");
    assert_eq!(parsed["sections"]["printer"]["status"], "ok");
    assert_eq!(
        parsed["sections"]["printer"]["error_kind"],
        serde_json::Value::Null
    );
    assert_eq!(
        parsed["sections"]["printer"]["message"],
        serde_json::Value::Null
    );
    assert_eq!(parsed["sections"]["profiles"]["status"], "ok");
    assert_eq!(
        parsed["sections"]["profiles"]["error_kind"],
        serde_json::Value::Null
    );
    assert_eq!(
        parsed["sections"]["profiles"]["message"],
        serde_json::Value::Null
    );

    let format_json_output = run_doctor(&dir, &config_path, &["--format", "json"]);
    assert_eq!(format_json_output.status.code(), Some(0));
    assert!(format_json_output.stderr.is_empty());
    assert_eq!(format_json_output.stdout, json_output.stdout);
}

#[test]
fn documented_doctor_failure_example_reports_exit_one_and_omits_sentinels() {
    let doctor_doc = read_doc("docs/doctor.md");
    let documented_failure_text = documented_doctor_text(&doctor_doc, "Status: error");

    let dir = TempDir::new("failure");
    let config_path = dir.path().join("sentinel-doctor-config.toml");
    let config_contents = "\
[printer]
base_url = \"ftp://sentinel-printer.invalid\"
api_key = \"sentinel-doctor-api-key\"

[profiles]
qidi_studio_roots = [\"/synthetic/qidi-studio\"]
orca_slicer_roots = [\"/synthetic/orca-slicer\"]
";
    fs::write(&config_path, config_contents).expect("write invalid synthetic doctor configuration");

    let sentinels = vec![
        config_path.display().to_string(),
        "sentinel-doctor-config.toml".to_string(),
        "sentinel-doctor-api-key".to_string(),
        "ftp://sentinel-printer.invalid".to_string(),
        "sentinel-printer.invalid".to_string(),
        "/synthetic/qidi-studio".to_string(),
        "/synthetic/orca-slicer".to_string(),
    ];

    let text_output = run_doctor(&dir, &config_path, &[]);
    assert_eq!(text_output.status.code(), Some(1));
    assert!(text_output.stderr.is_empty());
    let text_stdout = String::from_utf8(text_output.stdout).expect("UTF-8 doctor failure text");
    assert_eq!(
        text_stdout,
        format!("{documented_failure_text}\n"),
        "CLI failure text output diverged from docs/doctor.md"
    );
    assert_no_sentinels(&text_stdout, &sentinels, "failure text output");

    let json_output = run_doctor(&dir, &config_path, &["--json"]);
    assert_eq!(json_output.status.code(), Some(1));
    assert!(json_output.stderr.is_empty());
    let json_stdout = String::from_utf8(json_output.stdout).expect("UTF-8 doctor failure JSON");
    assert_no_sentinels(&json_stdout, &sentinels, "failure JSON output");
    let parsed: serde_json::Value =
        serde_json::from_str(&json_stdout).expect("parse doctor failure JSON");
    assert_fixed_doctor_json_contract(&parsed);
    assert_eq!(parsed["status"], "error");
    assert_eq!(parsed["sections"]["printer"]["status"], "error");
    assert_eq!(
        parsed["sections"]["printer"]["error_kind"],
        "invalid_printer_config"
    );
    assert_eq!(
        parsed["sections"]["printer"]["message"],
        "printer.base_url must use http or https"
    );
    assert_eq!(parsed["sections"]["profiles"]["status"], "ok");
    assert_eq!(
        parsed["sections"]["profiles"]["error_kind"],
        serde_json::Value::Null
    );
    assert_eq!(
        parsed["sections"]["profiles"]["message"],
        serde_json::Value::Null
    );

    let missing_path = dir.path().join("sentinel-missing-config.toml");
    let missing_output = run_doctor(&dir, &missing_path, &[]);
    assert_eq!(missing_output.status.code(), Some(1));
    assert!(missing_output.stderr.is_empty());
    let missing_stdout =
        String::from_utf8(missing_output.stdout).expect("UTF-8 missing doctor text");
    assert_eq!(
        missing_stdout,
        "Status: error\nPrinter: error [config_read]: could not read configuration file\nProfiles: error [config_read]: could not read configuration file\n"
    );
    assert_no_sentinels(
        &missing_stdout,
        &[
            missing_path.display().to_string(),
            "sentinel-missing-config.toml".to_string(),
        ],
        "missing-file output",
    );
}

#[test]
fn documentation_states_doctor_contract_privacy_exit_and_non_goals() {
    let readme = read_doc("README.md");
    assert!(readme.contains("qidic doctor"));
    assert!(readme.contains("docs/doctor.md"));
    assert_prose_contains(
        &readme,
        "README",
        "qidic doctor checks whether the resolved local configuration file is readable",
    );
    assert_prose_contains(
        &readme,
        "README",
        "always prints a complete diagnostic report to stdout with empty stderr",
    );
    assert_prose_contains(
        &readme,
        "README",
        "exits 0 only when the file is readable, valid TOML and both sections are ok",
    );
    assert_prose_contains(
        &readme,
        "README",
        "missing, malformed or invalid configuration still produces a report and exits 1",
    );
    assert_prose_contains(
        &readme,
        "README",
        "never probes the network, constructs printer clients, reads profiles, runs subprocesses, writes files or adds an MCP tool",
    );

    let configuration = read_doc("docs/configuration.md");
    assert!(configuration.contains("qidic doctor"));
    assert!(configuration.contains("doctor.md"));
    assert_prose_contains(
        &configuration,
        "configuration doc",
        "qidic doctor reports both sections independently as ok or error",
    );
    assert_prose_contains(
        &configuration,
        "configuration doc",
        "a missing, unreadable or malformed file reports both sections error with config_read",
    );
    assert_prose_contains(
        &configuration,
        "configuration doc",
        "qidic doctor always writes its complete text or JSON report to stdout with empty stderr and exits 0 only when both sections are ok",
    );

    let doctor = read_doc("docs/doctor.md");
    for heading in [
        "## Usage",
        "## Path resolution",
        "## Independent section validation",
        "## Fixed text and JSON contract",
        "## Exit semantics",
        "## Privacy guarantees",
        "## Non-goals",
    ] {
        assert!(doctor.contains(heading), "doctor doc missing {heading}");
    }
    for needle in [
        "--config PATH",
        "QIDIC_CONFIG",
        "qidic.toml",
        "ConfigFile::load()",
        "invalid_printer_config",
        "invalid_profile_config",
        "config_read",
        "could not read configuration file",
        "configuration file is not valid TOML",
        "missing [printer] section",
        "`status`, `sections`",
        "`printer`, `profiles`",
        "`error_kind`",
        "`message`",
        "--format text",
        "--format json",
        "--json",
        "Error [internal]: <message>",
        "Exit `0`",
        "Exit `1`",
        "api_key",
        "base_url",
        "MCP tool",
    ] {
        assert!(doctor.contains(needle), "doctor doc missing {needle:?}");
    }
    for prose in [
        "resolves the configuration path with the same order as the other commands",
        "validates the printer and profiles sections independently",
        "configured profile root paths do not need to exist",
        "always written to stdout, including missing-file, malformed-TOML and section-validation results, and stderr stays empty",
        "no other fields at any level",
        "pretty-printed with stable field order and ends with a newline",
        "Exit 0 only when the configuration file is readable, valid TOML and both sections report ok",
        "Exit 1 when the configuration file is missing or unreadable, is not valid TOML, or either section reports error",
        "never contain the configuration file path, absolute profile root paths, configuration values including base_url and api_key, raw configuration or profile file contents or secrets",
        "probe the network, contact the configured printer or check printer status",
        "construct or use printer clients, Moonraker clients or status observers",
        "read profile roots or profile files, check root existence, scan presets or resolve profile inheritance",
        "start or invoke a slicer, printer tool or any other subprocess",
        "write or repair configuration, profile, temporary or system files",
        "add, change or expose an MCP tool",
    ] {
        assert_prose_contains(&doctor, "doctor doc", prose);
    }
}
