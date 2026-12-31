use std::process::Command;

fn qidic() -> Command {
    Command::new(env!("CARGO_BIN_EXE_qidic"))
}

#[test]
fn help_output_lists_qidic_usage() {
    let output = qidic().arg("--help").output().expect("run qidic --help");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 help output");
    assert!(stdout.contains("Usage: qidic"));
    assert!(stdout.contains("Read-only QIDI printer status and local profile inspection"));
}

#[test]
fn version_output_matches_package_version() {
    let output = qidic()
        .arg("--version")
        .output()
        .expect("run qidic --version");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let stdout = String::from_utf8(output.stdout).expect("utf-8 version output");
    assert_eq!(
        stdout.trim(),
        format!("qidic {}", env!("CARGO_PKG_VERSION"))
    );
}

mod support;

use std::net::TcpListener;

use qidi_mcp::model::{PrinterStatus, Readiness};
use serde_json::json;
use support::{KlipperState, MockServer, TempConfig};

fn printer_config(base_url: &str, timeout_ms: u64) -> TempConfig {
    TempConfig::new(&format!(
        "[printer]\nbase_url = \"{base_url}\"\ntimeout_ms = {timeout_ms}\n"
    ))
}

#[test]
fn status_text_succeeds_without_a_slicer() {
    let server = MockServer::start(KlipperState::Ready);
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 status output");
    assert!(stdout.contains("Readiness: ready"));
    assert!(stdout.contains("Progress: 0%"));
    assert!(stdout.contains("Nozzle temperature: 210 C"));
    assert!(stdout.contains("Bed temperature: 60 C"));
    assert!(stdout.contains("Chamber temperature: unavailable"));
    server.assert_read_only();
}

#[test]
fn status_json_matches_the_typed_status() {
    let server = MockServer::start(KlipperState::Ready);
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["status", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status --json");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 status output");
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("status JSON");
    let expected = json!({
        "readiness": "ready",
        "progress": 0.0,
        "nozzle_temperature": 210.0,
        "bed_temperature": 60.0,
        "chamber_temperature": null
    });
    assert_eq!(value, expected);

    let decoded: PrinterStatus = serde_json::from_value(value).expect("decode status");
    assert_eq!(decoded.readiness, Readiness::Ready);
    assert_eq!(decoded.progress, Some(0.0));
    assert_eq!(decoded.chamber_temperature, None);
    server.assert_read_only();
}

#[test]
fn status_format_json_option_matches_json_flag() {
    let server = MockServer::start(KlipperState::Starting);
    let config = printer_config(&server.base_url(), 2_000);

    let output = qidic()
        .args(["status", "--format", "json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status --format json");

    assert!(output.status.success());
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("status JSON output");
    assert_eq!(
        value,
        json!({
            "readiness": "starting",
            "progress": null,
            "nozzle_temperature": null,
            "bed_temperature": null,
            "chamber_temperature": null
        })
    );
    server.assert_read_only();
}

#[test]
fn status_connection_failure_exits_nonzero() {
    let listener =
        TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("bind unused local port");
    let addr = listener.local_addr().expect("unused port address");
    drop(listener);
    let config = printer_config(&format!("http://{addr}"), 500);

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with unreachable printer");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("connection"));
    assert!(stderr.contains("could not connect to printer"));
}

#[test]
fn status_succeeds_when_profiles_section_is_broken() {
    let server = MockServer::start(KlipperState::Ready);
    let config = TempConfig::new(&format!(
        "[printer]\nbase_url = \"{}\"\ntimeout_ms = 2000\n\n[profiles]\nqidi_studio_roots = [\"relative/path\"]\nunknown = 1\n",
        server.base_url()
    ));

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with broken profiles section");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 status output");
    assert!(stdout.contains("Readiness: ready"));
    server.assert_read_only();
}

#[test]
fn status_missing_config_exits_nonzero() {
    let config = TempConfig::new("");
    std::fs::remove_file(config.path()).expect("remove temp config");

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with missing config");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("config_read"));
    assert!(stderr.contains("could not read configuration file"));
}

#[test]
fn status_malformed_config_does_not_leak_api_key() {
    let secret = "cli-secret-sentinel";
    let config = TempConfig::new(&format!(
        "[printer]\nbase_url = \"http://printer.local\"\napi_key = \"{secret}\n"
    ));

    let output = qidic()
        .args(["status", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic status with malformed config");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("config_read"));
    assert!(!stderr.contains(secret));
}

mod fixtures {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use serde_json::{Value, json};

    pub struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        pub fn new() -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "qidi-mcp-cli-profiles-test-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp directory");
            Self { path }
        }

        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    pub fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture directory");
        }
        fs::write(path, contents).expect("write fixture file");
    }

    pub fn write_json(path: &Path, value: &Value) {
        write(path, &value.to_string());
    }

    pub fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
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
                    out.insert(relative, fs::read(&path).expect("read fixture file"));
                }
            }
        }

        let mut out = BTreeMap::new();
        visit(root, root, &mut out);
        out
    }

    pub struct ProfileRoots {
        pub qidi_bundled: PathBuf,
        pub qidi_user: PathBuf,
        pub orca_bundled: PathBuf,
        pub orca_user: PathBuf,
    }

    pub fn write_profile_fixtures(base: &Path) -> ProfileRoots {
        let qidi_bundled = base.join("qidi-bundled");
        let qidi_user = base.join("qidi-user");
        let orca_bundled = base.join("orca-bundled");
        let orca_user = base.join("orca-user");

        write_json(
            &qidi_bundled.join("Q Series.json"),
            &json!({
                "name": "Q Series",
                "machine_list": [
                    {"name": "Shared Profile", "sub_path": "machine/Shared Profile.json"},
                    {"name": "Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"}
                ],
                "process_list": [
                    {"name": "0.20mm Standard", "sub_path": "process/0.20mm Standard.json"}
                ]
            }),
        );
        write_json(
            &qidi_bundled.join("Q Series/machine/Shared Profile.json"),
            &json!({
                "type": "machine",
                "name": "Shared Profile",
                "instantiation": "true"
            }),
        );
        write_json(
            &qidi_bundled.join("Q Series/machine/Qidi Q2 0.4 nozzle.json"),
            &json!({
                "type": "machine",
                "name": "Q2 0.4 nozzle",
                "instantiation": "true"
            }),
        );
        write_json(
            &qidi_bundled.join("Q Series/process/0.20mm Standard.json"),
            &json!({
                "type": "process",
                "name": "0.20mm Standard"
            }),
        );
        write_json(
            &qidi_user.join("machine/User Profile.json"),
            &json!({
                "type": "machine",
                "name": "User Profile",
                "instantiation": "true"
            }),
        );

        write_json(
            &orca_bundled.join("Qidi.json"),
            &json!({
                "name": "Qidi",
                "machine_list": [
                    {"name": "Shared Profile", "sub_path": "machine/Shared Profile.json"},
                    {"name": "Qidi Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"}
                ]
            }),
        );
        write_json(
            &orca_bundled.join("Qidi/machine/Shared Profile.json"),
            &json!({
                "type": "machine",
                "name": "Shared Profile",
                "instantiation": "true"
            }),
        );
        write_json(
            &orca_bundled.join("Qidi/machine/Qidi Q2 0.4 nozzle.json"),
            &json!({
                "type": "machine",
                "name": "Qidi Q2 0.4 nozzle",
                "instantiation": "true"
            }),
        );
        write_json(
            &orca_user.join("machine/Orca User Profile.json"),
            &json!({
                "type": "machine",
                "name": "Orca User Profile",
                "instantiation": "true"
            }),
        );

        ProfileRoots {
            qidi_bundled,
            qidi_user,
            orca_bundled,
            orca_user,
        }
    }

    pub fn profile_config(printer_url: &str, roots: &ProfileRoots) -> String {
        format!(
            "[printer]\nbase_url = \"{printer_url}\"\ntimeout_ms = 2000\n\n[profiles]\nqidi_studio_roots = [\"{}\", \"{}\"]\norca_slicer_roots = [\"{}\", \"{}\"]\n",
            roots.qidi_user.display(),
            roots.qidi_bundled.display(),
            roots.orca_user.display(),
            roots.orca_bundled.display(),
        )
    }
}

use fixtures::{TempDir, profile_config, snapshot_tree, write_json, write_profile_fixtures};
use qidi_mcp::model::{PresetKind, PresetOrigin, PresetSummary, ProfileList, Slicer};

fn qidi_summary(kind: PresetKind, origin: PresetOrigin, id: &str, name: &str) -> PresetSummary {
    PresetSummary {
        slicer: Slicer::QidiStudio,
        kind,
        origin,
        id: id.to_string(),
        name: name.to_string(),
    }
}

fn orca_summary(kind: PresetKind, origin: PresetOrigin, id: &str, name: &str) -> PresetSummary {
    PresetSummary {
        slicer: Slicer::OrcaSlicer,
        kind,
        origin,
        id: id.to_string(),
        name: name.to_string(),
    }
}

#[test]
fn profiles_list_text_is_stable_and_keeps_duplicate_names_across_slicers() {
    let dir = TempDir::new();
    let fixtures_root = dir.path().join("fixtures");
    let roots = write_profile_fixtures(&fixtures_root);
    let server = MockServer::start(KlipperState::Ready);
    let config = TempConfig::new(&profile_config(&server.base_url(), &roots));
    let before = snapshot_tree(&fixtures_root);

    let first = qidic()
        .args(["profiles", "list", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list");
    assert!(first.status.success());
    assert!(first.stderr.is_empty());
    let stdout = String::from_utf8(first.stdout).expect("utf-8 profiles output");
    let expected = "\
QIDI Studio machine bundled: Q2 0.4 nozzle [Q Series/machine/Qidi Q2 0.4 nozzle]
QIDI Studio machine bundled: Shared Profile [Q Series/machine/Shared Profile]
QIDI Studio machine user: User Profile [machine/User Profile]
QIDI Studio process bundled: 0.20mm Standard [Q Series/process/0.20mm Standard]
OrcaSlicer machine bundled: Qidi Q2 0.4 nozzle [Qidi/machine/Qidi Q2 0.4 nozzle]
OrcaSlicer machine bundled: Shared Profile [Qidi/machine/Shared Profile]
OrcaSlicer machine user: Orca User Profile [machine/Orca User Profile]";
    assert_eq!(stdout.trim_end(), expected);
    assert_eq!(stdout.matches("Shared Profile [").count(), 2);

    let second = qidic()
        .args(["profiles", "list", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list again");
    assert!(second.status.success());
    assert_eq!(second.stdout, stdout.as_bytes());
    assert!(server.requests().is_empty());
    assert_eq!(snapshot_tree(&fixtures_root), before);
}

#[test]
fn profiles_list_json_matches_typed_listing_with_stable_order() {
    let dir = TempDir::new();
    let fixtures_root = dir.path().join("fixtures");
    let roots = write_profile_fixtures(&fixtures_root);
    let server = MockServer::start(KlipperState::Ready);
    let config = TempConfig::new(&profile_config(&server.base_url(), &roots));
    let before = snapshot_tree(&fixtures_root);

    let output = qidic()
        .args(["profiles", "list", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list --json");
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("profiles JSON output");
    let decoded: ProfileList = serde_json::from_value(value.clone()).expect("decode profile list");
    let expected = ProfileList {
        presets: vec![
            qidi_summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Q Series/machine/Qidi Q2 0.4 nozzle",
                "Q2 0.4 nozzle",
            ),
            qidi_summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Q Series/machine/Shared Profile",
                "Shared Profile",
            ),
            qidi_summary(
                PresetKind::Machine,
                PresetOrigin::User,
                "machine/User Profile",
                "User Profile",
            ),
            qidi_summary(
                PresetKind::Process,
                PresetOrigin::Bundled,
                "Q Series/process/0.20mm Standard",
                "0.20mm Standard",
            ),
            orca_summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Qidi/machine/Qidi Q2 0.4 nozzle",
                "Qidi Q2 0.4 nozzle",
            ),
            orca_summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Qidi/machine/Shared Profile",
                "Shared Profile",
            ),
            orca_summary(
                PresetKind::Machine,
                PresetOrigin::User,
                "machine/Orca User Profile",
                "Orca User Profile",
            ),
        ],
        diagnostics: Vec::new(),
    };
    assert_eq!(decoded, expected);

    let shared: Vec<&PresetSummary> = decoded
        .presets
        .iter()
        .filter(|preset| preset.name == "Shared Profile")
        .collect();
    assert_eq!(shared.len(), 2);
    assert_ne!(shared[0].slicer, shared[1].slicer);
    assert_ne!(shared[0].id, shared[1].id);

    let again = qidic()
        .args(["profiles", "list", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list --json again");
    assert!(again.status.success());
    assert_eq!(again.stdout, output.stdout);
    assert!(server.requests().is_empty());
    assert_eq!(snapshot_tree(&fixtures_root), before);
}

#[test]
fn profiles_list_format_json_option_matches_json_flag() {
    let dir = TempDir::new();
    let fixtures_root = dir.path().join("fixtures");
    let roots = write_profile_fixtures(&fixtures_root);
    let config = TempConfig::new(&profile_config("http://127.0.0.1:1", &roots));

    let flag = qidic()
        .args(["profiles", "list", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list --json");
    let format = qidic()
        .args(["profiles", "list", "--format", "json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list --format json");

    assert!(flag.status.success());
    assert!(format.status.success());
    assert_eq!(flag.stdout, format.stdout);
}

#[test]
fn profiles_list_works_with_broken_printer_settings() {
    let dir = TempDir::new();
    let fixtures_root = dir.path().join("fixtures");
    let roots = write_profile_fixtures(&fixtures_root);
    let config = TempConfig::new(&profile_config("ftp://invalid-printer", &roots));

    let output = qidic()
        .args(["profiles", "list", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list with broken printer config");

    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let decoded: ProfileList = serde_json::from_slice(&output.stdout).expect("decode profile list");
    assert_eq!(decoded.presets.len(), 7);
}

#[test]
fn profiles_list_reports_broken_inheritance_without_hiding_valid_presets() {
    let dir = TempDir::new();
    let user_root = dir.path().join("fixtures/user");
    write_json(
        &user_root.join("machine/Cycle A.json"),
        &json!({"type": "machine", "name": "Cycle A", "inherits": "Cycle B"}),
    );
    write_json(
        &user_root.join("machine/Cycle B.json"),
        &json!({"type": "machine", "name": "Cycle B", "inherits": "Cycle A"}),
    );
    write_json(
        &user_root.join("machine/Valid.json"),
        &json!({"type": "machine", "name": "Valid"}),
    );
    let other_root = dir.path().join("fixtures/empty");
    std::fs::create_dir_all(&other_root).expect("create empty root");
    let config = TempConfig::new(&format!(
        "[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        user_root.display(),
        other_root.display(),
    ));

    let output = qidic()
        .args(["profiles", "list", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list with cycle");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("utf-8 profiles output");
    assert!(stdout.contains("Valid [machine/Valid]"));
    assert!(!stdout.contains("Cycle A ["));
    let stderr = String::from_utf8(output.stderr).expect("utf-8 diagnostics");
    assert!(stderr.contains("cyclic inheritance chain"));
    assert!(stderr.contains("machine/Cycle A"));
    assert!(!stderr.contains(&dir.path().display().to_string()));

    let json = qidic()
        .args(["profiles", "list", "--json", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list --json with cycle");
    assert!(json.status.success());
    let decoded: ProfileList = serde_json::from_slice(&json.stdout).expect("decode profile list");
    assert_eq!(decoded.presets.len(), 1);
    assert!(decoded.diagnostics.iter().any(|diagnostic| {
        diagnostic.slicer == Slicer::QidiStudio
            && diagnostic.id == "machine/Cycle A"
            && diagnostic.message.contains("cyclic inheritance chain")
    }));
    assert!(decoded.diagnostics.iter().all(|diagnostic| {
        !diagnostic
            .message
            .contains(&dir.path().display().to_string())
    }));
}

#[test]
fn profiles_list_missing_config_exits_nonzero() {
    let config = TempConfig::new("");
    std::fs::remove_file(config.path()).expect("remove temp config");

    let output = qidic()
        .args(["profiles", "list", "--config"])
        .arg(config.path())
        .output()
        .expect("run qidic profiles list with missing config");

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("utf-8 error output");
    assert!(stderr.contains("config_read"));
}
