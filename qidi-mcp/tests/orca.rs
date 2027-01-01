mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qidi_mcp::config::ConfigFile;
use qidi_mcp::model::{PresetKind, PresetOrigin, PresetSummary, Slicer};
use qidi_mcp::orca::OrcaIndex;
use qidi_mcp::roots::{Platform, ProfileRoot, RootEnvironment, resolve_profile_roots};
use serde_json::{Value, json};
use support::TempConfig;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("qidi-mcp-orca-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).expect("create temp directory");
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

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, contents).expect("write fixture file");
}

fn write_json(path: &Path, value: &Value) {
    write(path, &value.to_string());
}

fn write_preset(root: &Path, relative: &str, value: Value) {
    write_json(&root.join(relative), &value);
}

fn orca_root(origin: PresetOrigin, path: PathBuf) -> ProfileRoot {
    ProfileRoot {
        slicer: Slicer::OrcaSlicer,
        origin,
        path,
    }
}

fn summary(kind: PresetKind, origin: PresetOrigin, id: &str, name: &str) -> PresetSummary {
    PresetSummary {
        slicer: Slicer::OrcaSlicer,
        kind,
        origin,
        id: id.to_string(),
        name: name.to_string(),
    }
}

/// Synthetic bundled fixture modeled on OrcaSlicer's vendor index layout.
fn write_bundled_fixture(root: &Path) {
    write_json(
        &root.join("Qidi.json"),
        &json!({
            "name": "Qidi",
            "version": "02.04.00.26",
            "machine_model_list": [
                {"name": "Qidi Q2", "sub_path": "machine/Qidi Q2.json"},
                {"name": "Qidi Q2C", "sub_path": "machine/Qidi Q2C.json"}
            ],
            "machine_list": [
                {"name": "fdm_machine_common", "sub_path": "machine/fdm_machine_common.json"},
                {"name": "fdm_qidi_common", "sub_path": "machine/fdm_qidi_common.json"},
                {"name": "Qidi Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"},
                {"name": "Qidi Q2C 0.4 nozzle", "sub_path": "machine/Qidi Q2C 0.4 nozzle.json"}
            ],
            "process_list": [
                {"name": "fdm_process_common", "sub_path": "process/fdm_process_common.json"},
                {"name": "fdm_process_qidi_common", "sub_path": "process/fdm_process_qidi_common.json"},
                {"name": "0.20mm Standard @Qidi Q2", "sub_path": "process/0.20mm Standard @Qidi Q2.json"},
                {"name": "0.20mm Standard @Qidi Q2C", "sub_path": "process/0.20mm Standard @Qidi Q2C.json"}
            ],
            "filament_list": [
                {"name": "Generic PLA", "sub_path": "filament/Generic PLA.json"},
                {"name": "Generic PETG", "sub_path": "filament/Generic PETG.json"},
                {"name": "Generic PLA @Qidi", "sub_path": "filament/Generic PLA @Qidi.json"},
                {"name": "Generic PETG @Qidi", "sub_path": "filament/Generic PETG @Qidi.json"}
            ],
            "unknown_list": [
                {"name": "Ignored", "sub_path": "machine/Ignored.json"}
            ]
        }),
    );
    write_json(
        &root.join("blacklist.json"),
        &json!({
            "filament": ["GFSA03"],
            "process": ["GP008"]
        }),
    );
    write_preset(
        root,
        "Qidi/machine/fdm_machine_common.json",
        json!({
            "type": "machine",
            "name": "fdm_machine_common",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Qidi/machine/fdm_qidi_common.json",
        json!({
            "type": "machine",
            "name": "fdm_qidi_common",
            "inherits": "fdm_machine_common",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Qidi/machine/Qidi Q2 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Qidi Q2 0.4 nozzle",
            "inherits": "fdm_qidi_common",
            "from": "system",
            "instantiation": "true",
            "printer_model": "Qidi Q2",
            "default_print_profile": "0.20mm Standard @Qidi Q2"
        }),
    );
    write_preset(
        root,
        "Qidi/machine/Qidi Q2C 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Qidi Q2C 0.4 nozzle",
            "inherits": "fdm_qidi_common",
            "from": "system",
            "instantiation": "true",
            "printer_model": "Qidi Q2C",
            "default_print_profile": "0.20mm Standard @Qidi Q2C"
        }),
    );
    write_preset(
        root,
        "Qidi/process/fdm_process_common.json",
        json!({
            "type": "process",
            "name": "fdm_process_common",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Qidi/process/fdm_process_qidi_common.json",
        json!({
            "type": "process",
            "name": "fdm_process_qidi_common",
            "inherits": "fdm_process_common",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Qidi/process/0.20mm Standard @Qidi Q2.json",
        json!({
            "type": "process",
            "name": "0.20mm Standard @Qidi Q2",
            "inherits": "fdm_process_qidi_common",
            "from": "system",
            "instantiation": "true"
        }),
    );
    write_preset(
        root,
        "Qidi/process/0.20mm Standard @Qidi Q2C.json",
        json!({
            "type": "process",
            "name": "0.20mm Standard @Qidi Q2C",
            "inherits": "fdm_process_qidi_common",
            "from": "system",
            "instantiation": "true"
        }),
    );
    write_preset(
        root,
        "Qidi/filament/Generic PLA.json",
        json!({
            "type": "filament",
            "name": "Generic PLA",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Qidi/filament/Generic PETG.json",
        json!({
            "type": "filament",
            "name": "Generic PETG",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Qidi/filament/Generic PLA @Qidi.json",
        json!({
            "type": "filament",
            "name": "Generic PLA @Qidi",
            "inherits": "Generic PLA",
            "from": "system",
            "instantiation": "true"
        }),
    );
    write_preset(
        root,
        "Qidi/filament/Generic PETG @Qidi.json",
        json!({
            "type": "filament",
            "name": "Generic PETG @Qidi",
            "inherits": "Generic PETG",
            "from": "system",
            "instantiation": "true"
        }),
    );
}

/// Synthetic user fixture with machine, process and filament presets.
fn write_user_fixture(root: &Path) {
    write_preset(
        root,
        "machine/Qidi Q2 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Qidi Q2 0.4 nozzle",
            "inherits": "Qidi Q2 0.4 nozzle",
            "from": "User",
            "instantiation": "true"
        }),
    );
    write_preset(
        root,
        "process/My Q2 profile.json",
        json!({
            "type": "process",
            "name": "My Q2 profile",
            "inherits": "0.20mm Standard @Qidi Q2",
            "from": "User",
            "instantiation": "true"
        }),
    );
    write_preset(
        root,
        "filament/My PLA.json",
        json!({
            "type": "filament",
            "name": "My PLA",
            "inherits": "Generic PLA @Qidi",
            "from": "User",
            "instantiation": "true"
        }),
    );
}

fn resolved_explicit_roots(dir: &TempDir, bundled: &Path, user: &Path) -> Vec<ProfileRoot> {
    let home = dir.path().join("home");
    fs::create_dir_all(&home).expect("create fixture home");
    let env = RootEnvironment {
        platform: Platform::Linux,
        home,
        xdg_config_home: None,
        applications_dir: dir.path().join("Applications"),
        system_data_dirs: Vec::new(),
    };
    let contents = format!(
        "[profiles]\norca_slicer_roots = [\"{}\", \"{}\"]\n",
        bundled.display(),
        user.display()
    );
    let config = TempConfig::new(&contents);
    let profiles = ConfigFile::new(config.path())
        .profiles()
        .expect("valid explicit roots");
    let roots = resolve_profile_roots(&profiles, &env);
    assert_eq!(roots.len(), 2);
    assert_eq!(roots[0].origin, PresetOrigin::Bundled);
    assert_eq!(roots[1].origin, PresetOrigin::User);
    roots
}

#[test]
fn bundled_fixture_indexes_kinds_and_keeps_q2_and_q2c_distinct() {
    let dir = TempDir::new();
    let root = dir.path().join("profiles");
    write_bundled_fixture(&root);

    let index = OrcaIndex::build(&[orca_root(PresetOrigin::Bundled, root)]);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );

    let summaries = index.summaries();
    assert_eq!(
        summaries,
        vec![
            summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Qidi/machine/Qidi Q2 0.4 nozzle",
                "Qidi Q2 0.4 nozzle"
            ),
            summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Qidi/machine/Qidi Q2C 0.4 nozzle",
                "Qidi Q2C 0.4 nozzle"
            ),
            summary(
                PresetKind::Process,
                PresetOrigin::Bundled,
                "Qidi/process/0.20mm Standard @Qidi Q2",
                "0.20mm Standard @Qidi Q2"
            ),
            summary(
                PresetKind::Process,
                PresetOrigin::Bundled,
                "Qidi/process/0.20mm Standard @Qidi Q2C",
                "0.20mm Standard @Qidi Q2C"
            ),
            summary(
                PresetKind::Filament,
                PresetOrigin::Bundled,
                "Qidi/filament/Generic PETG @Qidi",
                "Generic PETG @Qidi"
            ),
            summary(
                PresetKind::Filament,
                PresetOrigin::Bundled,
                "Qidi/filament/Generic PLA @Qidi",
                "Generic PLA @Qidi"
            ),
        ]
    );

    let q2 = summaries
        .iter()
        .find(|entry| entry.name == "Qidi Q2 0.4 nozzle")
        .expect("Q2 machine preset");
    let q2c = summaries
        .iter()
        .find(|entry| entry.name == "Qidi Q2C 0.4 nozzle")
        .expect("Q2C machine preset");
    assert_ne!(q2.id, q2c.id);
    assert_ne!(q2.name, q2c.name);
    assert!(
        summaries
            .iter()
            .all(|entry| entry.slicer == Slicer::OrcaSlicer)
    );

    // Machine model files are not presets.
    assert!(
        !index
            .entries()
            .iter()
            .any(|entry| entry.summary.id == "Qidi/machine/Qidi Q2")
    );

    // Hidden bases stay in the index for inheritance but not in listings.
    let machine_base = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "Qidi/machine/fdm_qidi_common")
        .expect("hidden machine base");
    assert!(!machine_base.selectable);
    assert_eq!(machine_base.inherits.as_deref(), Some("fdm_machine_common"));
    let process_base = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "Qidi/process/fdm_process_qidi_common")
        .expect("hidden process base");
    assert!(!process_base.selectable);
    assert_eq!(process_base.inherits.as_deref(), Some("fdm_process_common"));
}

#[test]
fn resolved_bundled_and_user_fixtures_preserve_origin_and_identity() {
    let dir = TempDir::new();
    let bundled = dir.path().join("orca-bundled");
    let user = dir.path().join("orca-user");
    write_bundled_fixture(&bundled);
    write_user_fixture(&user);

    let roots = resolved_explicit_roots(&dir, &bundled, &user);
    let index = OrcaIndex::build(&roots);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );

    let summaries = index.summaries();
    let same_name: Vec<&PresetSummary> = summaries
        .iter()
        .filter(|entry| entry.name == "Qidi Q2 0.4 nozzle")
        .collect();
    assert_eq!(same_name.len(), 2);
    assert_eq!(same_name[0].origin, PresetOrigin::Bundled);
    assert_eq!(same_name[1].origin, PresetOrigin::User);
    assert_ne!(same_name[0].id, same_name[1].id);

    assert!(summaries.contains(&summary(
        PresetKind::Machine,
        PresetOrigin::User,
        "machine/Qidi Q2 0.4 nozzle",
        "Qidi Q2 0.4 nozzle"
    )));
    assert!(summaries.contains(&summary(
        PresetKind::Process,
        PresetOrigin::User,
        "process/My Q2 profile",
        "My Q2 profile"
    )));
    assert!(summaries.contains(&summary(
        PresetKind::Filament,
        PresetOrigin::User,
        "filament/My PLA",
        "My PLA"
    )));

    let user_process = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "process/My Q2 profile")
        .expect("user process preset");
    assert_eq!(
        user_process.inherits.as_deref(),
        Some("0.20mm Standard @Qidi Q2")
    );
}

#[test]
fn vendor_identity_uses_resolved_directory_not_display_name() {
    let dir = TempDir::new();
    let root = dir.path().join("profiles");
    write_json(
        &root.join("Custom.json"),
        &json!({
            "name": "Custom Printer",
            "machine_list": [
                {"name": "My Machine", "sub_path": "machine/My Machine.json"}
            ]
        }),
    );
    write_preset(
        &root,
        "Custom/machine/My Machine.json",
        json!({
            "type": "machine",
            "name": "My Machine",
            "instantiation": "true"
        }),
    );

    let index = OrcaIndex::build(&[orca_root(PresetOrigin::Bundled, root)]);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );
    assert_eq!(
        index.summaries(),
        vec![summary(
            PresetKind::Machine,
            PresetOrigin::Bundled,
            "Custom/machine/My Machine",
            "My Machine"
        )]
    );
}

#[cfg(unix)]
#[test]
fn unreadable_user_directories_emit_isolated_diagnostics() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new();
    let user = dir.path().join("orca-user");
    write_preset(
        &user,
        "machine/Valid.json",
        json!({
            "type": "machine",
            "name": "Valid",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Blocked Process.json",
        json!({
            "type": "process",
            "name": "Blocked Process",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "machine/nested/Hidden.json",
        json!({
            "type": "machine",
            "name": "Hidden",
            "instantiation": "true"
        }),
    );

    let blocked_kind = user.join("process");
    let blocked_nested = user.join("machine/nested");
    fs::set_permissions(&blocked_kind, fs::Permissions::from_mode(0o000))
        .expect("make process directory unreadable");
    fs::set_permissions(&blocked_nested, fs::Permissions::from_mode(0o000))
        .expect("make nested directory unreadable");
    if fs::read_dir(&blocked_kind).is_ok() || fs::read_dir(&blocked_nested).is_ok() {
        fs::set_permissions(&blocked_kind, fs::Permissions::from_mode(0o755))
            .expect("restore process directory");
        fs::set_permissions(&blocked_nested, fs::Permissions::from_mode(0o755))
            .expect("restore nested directory");
        return;
    }

    let index = OrcaIndex::build(&[orca_root(PresetOrigin::User, user)]);
    fs::set_permissions(&blocked_kind, fs::Permissions::from_mode(0o755))
        .expect("restore process directory");
    fs::set_permissions(&blocked_nested, fs::Permissions::from_mode(0o755))
        .expect("restore nested directory");

    assert_eq!(
        index.summaries(),
        vec![summary(
            PresetKind::Machine,
            PresetOrigin::User,
            "machine/Valid",
            "Valid"
        )]
    );
    let diagnostics = index.diagnostics();
    assert!(diagnostics.iter().any(|entry| {
        entry.origin == PresetOrigin::User
            && entry.kind == Some(PresetKind::Process)
            && entry.id == "process"
            && entry.message == "could not read user profile directory"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.origin == PresetOrigin::User
            && entry.kind == Some(PresetKind::Machine)
            && entry.id == "machine/nested"
            && entry.message == "could not read user profile directory"
    }));
    assert!(diagnostics.iter().all(|entry| {
        !entry.id.contains("/tmp")
            && !entry.message.contains("/tmp")
            && !entry.id.starts_with('/')
            && !entry.message.starts_with('/')
    }));
}

#[test]
fn combo_bundle_name_does_not_synthesize_q2c() {
    let dir = TempDir::new();
    let root = dir.path().join("profiles");
    write_json(
        &root.join("Qidi.json"),
        &json!({
            "name": "Qidi",
            "machine_model_list": [
                {"name": "Qidi Q2", "sub_path": "machine/Qidi Q2.json"}
            ],
            "machine_list": [
                {"name": "fdm_qidi_common", "sub_path": "machine/fdm_qidi_common.json"},
                {"name": "Qidi Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"}
            ],
            "process_list": [
                {"name": "fdm_process_qidi_common", "sub_path": "process/fdm_process_qidi_common.json"},
                {"name": "0.20mm Standard @Qidi Q2 Combo", "sub_path": "process/0.20mm Standard @Qidi Q2 Combo.json"}
            ]
        }),
    );
    write_preset(
        &root,
        "Qidi/machine/fdm_qidi_common.json",
        json!({
            "type": "machine",
            "name": "fdm_qidi_common",
            "instantiation": "false"
        }),
    );
    write_preset(
        &root,
        "Qidi/machine/Qidi Q2 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Qidi Q2 0.4 nozzle",
            "inherits": "fdm_qidi_common",
            "instantiation": "true",
            "printer_model": "Qidi Q2"
        }),
    );
    write_preset(
        &root,
        "Qidi/process/fdm_process_qidi_common.json",
        json!({
            "type": "process",
            "name": "fdm_process_qidi_common",
            "instantiation": "false"
        }),
    );
    write_preset(
        &root,
        "Qidi/process/0.20mm Standard @Qidi Q2 Combo.json",
        json!({
            "type": "process",
            "name": "0.20mm Standard @Qidi Q2 Combo",
            "inherits": "fdm_process_qidi_common",
            "instantiation": "true"
        }),
    );

    let index = OrcaIndex::build(&[orca_root(PresetOrigin::Bundled, root)]);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );
    assert_eq!(
        index
            .entries()
            .iter()
            .filter(|entry| entry.selectable)
            .count(),
        2
    );
    assert!(
        index
            .entries()
            .iter()
            .all(|entry| !entry.summary.name.contains("Q2C") && !entry.summary.id.contains("Q2C"))
    );
    assert!(
        index
            .summaries()
            .iter()
            .any(|entry| entry.name == "0.20mm Standard @Qidi Q2 Combo")
    );
}

#[test]
fn invalid_sources_are_isolated_and_diagnostics_hide_absolute_paths() {
    let dir = TempDir::new();
    let bundled = dir.path().join("orca-bundled");
    let user = dir.path().join("orca-user");

    write(&bundled.join("Broken.json"), "{not json");
    write_json(
        &bundled.join("Qidi.json"),
        &json!({
            "name": "Qidi",
            "machine_list": [
                {"name": "Qidi Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"},
                {"name": "Missing Machine", "sub_path": "machine/Missing Machine.json"},
                {"name": "Broken Machine", "sub_path": "machine/Broken Machine.json"},
                {"name": "Wrong Kind", "sub_path": "machine/Wrong Kind.json"},
                {"name": "Escaping", "sub_path": "../escape.json"}
            ],
            "process_list": "not a list"
        }),
    );
    write_preset(
        &bundled,
        "Qidi/machine/Qidi Q2 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Qidi Q2 0.4 nozzle",
            "inherits": "fdm_qidi_common",
            "instantiation": "true"
        }),
    );
    write(
        &bundled.join("Qidi/machine/Broken Machine.json"),
        "{not json",
    );
    write_preset(
        &bundled,
        "Qidi/machine/Wrong Kind.json",
        json!({
            "type": "process",
            "name": "Wrong Kind",
            "instantiation": "true"
        }),
    );

    write_preset(
        &user,
        "machine/Valid User.json",
        json!({
            "type": "machine",
            "name": "Valid User",
            "inherits": "Qidi Q2 0.4 nozzle",
            "instantiation": "true"
        }),
    );
    write(&user.join("process/Broken User.json"), "{not json");
    write_preset(
        &user,
        "filament/No Name.json",
        json!({"type": "filament", "instantiation": "true"}),
    );

    let index = OrcaIndex::build(&[
        orca_root(PresetOrigin::Bundled, bundled.clone()),
        orca_root(PresetOrigin::User, user.clone()),
    ]);

    let ids: Vec<&str> = index
        .entries()
        .iter()
        .map(|entry| entry.summary.id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["Qidi/machine/Qidi Q2 0.4 nozzle", "machine/Valid User"]
    );

    let diagnostics = index.diagnostics();
    assert!(
        diagnostics
            .iter()
            .any(|entry| entry.id == "Broken" && entry.message == "vendor index is not valid JSON")
    );
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Qidi/machine/Missing Machine" && entry.message == "preset file is missing"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Qidi/machine/Broken Machine"
            && entry.message == "preset file is not valid JSON"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Qidi/machine/Wrong Kind"
            && entry.message == "preset type does not match its location"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Qidi/machine" && entry.message == "preset path is not a safe relative path"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Qidi" && entry.message == "process_list must be a JSON list"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "process/Broken User" && entry.message == "preset file is not valid JSON"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "filament/No Name" && entry.message == "preset is missing a name"
    }));

    let temp_root = dir.path().to_string_lossy();
    assert!(diagnostics.iter().all(|entry| {
        !entry.id.contains(temp_root.as_ref()) && !entry.message.contains(temp_root.as_ref())
    }));
    let debug = format!("{:?}", index);
    assert!(!debug.contains(dir.path().to_string_lossy().as_ref()));
}

#[test]
fn ignores_qidi_studio_roots() {
    let dir = TempDir::new();
    let root = dir.path().join("qidi-profiles");
    write_json(
        &root.join("Qidi.json"),
        &json!({
            "name": "Qidi",
            "machine_list": [
                {"name": "Qidi Q2", "sub_path": "machine/Qidi Q2.json"}
            ]
        }),
    );
    write_preset(
        &root,
        "Qidi/machine/Qidi Q2.json",
        json!({"type": "machine", "name": "Qidi Q2", "instantiation": "true"}),
    );

    let index = OrcaIndex::build(&[ProfileRoot {
        slicer: Slicer::QidiStudio,
        origin: PresetOrigin::Bundled,
        path: root,
    }]);
    assert!(index.entries().is_empty());
    assert!(index.diagnostics().is_empty());
}

#[test]
fn inheritance_resolves_shared_hidden_bases_and_isolates_broken_chains() {
    let dir = TempDir::new();
    let user = dir.path().join("orca-user");

    write_preset(
        &user,
        "process/Shared Base.json",
        json!({
            "type": "process",
            "name": "Shared Base",
            "instantiation": "false",
            "layer_height": "0.2"
        }),
    );
    write_preset(
        &user,
        "process/Child One.json",
        json!({
            "type": "process",
            "name": "Child One",
            "inherits": "Shared Base",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Child Two.json",
        json!({
            "type": "process",
            "name": "Child Two",
            "inherits": "Shared Base",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Cycle A.json",
        json!({
            "type": "process",
            "name": "Cycle A",
            "inherits": "Cycle B",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Cycle B.json",
        json!({
            "type": "process",
            "name": "Cycle B",
            "inherits": "Cycle A",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/A Child Of Cycle.json",
        json!({
            "type": "process",
            "name": "A Child Of Cycle",
            "inherits": "Cycle A",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Cycle Child.json",
        json!({
            "type": "process",
            "name": "Cycle Child",
            "inherits": "Cycle A",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Self Cycle.json",
        json!({
            "type": "process",
            "name": "Self Cycle",
            "inherits": "Self Cycle",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Missing Parent Child.json",
        json!({
            "type": "process",
            "name": "Missing Parent Child",
            "inherits": "No Such Parent",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/one/Ambiguous Parent.json",
        json!({
            "type": "process",
            "name": "Ambiguous Parent",
            "instantiation": "false"
        }),
    );
    write_preset(
        &user,
        "process/two/Ambiguous Parent.json",
        json!({
            "type": "process",
            "name": "Ambiguous Parent",
            "instantiation": "false"
        }),
    );
    write_preset(
        &user,
        "process/Ambiguous Child.json",
        json!({
            "type": "process",
            "name": "Ambiguous Child",
            "inherits": "Ambiguous Parent",
            "instantiation": "true"
        }),
    );
    write(&user.join("process/Broken Parent.json"), "{not json");
    write_preset(
        &user,
        "process/Broken Child.json",
        json!({
            "type": "process",
            "name": "Broken Child",
            "inherits": "Broken Parent",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Valid Profile.json",
        json!({
            "type": "process",
            "name": "Valid Profile",
            "instantiation": "true"
        }),
    );

    let index = OrcaIndex::build(&[orca_root(PresetOrigin::User, user.clone())]);

    let summaries = index.summaries();
    let summary_names: Vec<&str> = summaries
        .iter()
        .map(|summary| summary.name.as_str())
        .collect();
    assert_eq!(
        summary_names,
        vec!["Child One", "Child Two", "Valid Profile"]
    );

    let base = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "process/Shared Base")
        .expect("hidden base entry");
    assert!(!base.selectable);
    assert!(base.resolved);
    assert!(
        index
            .entries()
            .iter()
            .find(|entry| entry.summary.id == "process/Cycle A")
            .is_some_and(|entry| !entry.resolved)
    );

    let diagnostics = index.diagnostics();
    let has_diagnostic = |id: &str, contains: &str| {
        diagnostics
            .iter()
            .any(|entry| entry.id == id && entry.message.contains(contains))
    };
    assert!(has_diagnostic(
        "process/Cycle A",
        "cyclic inheritance chain"
    ));
    assert!(has_diagnostic(
        "process/Cycle B",
        "cyclic inheritance chain"
    ));
    assert!(has_diagnostic(
        "process/A Child Of Cycle",
        "invalid parent: Cycle A"
    ));
    assert!(has_diagnostic(
        "process/Cycle Child",
        "invalid parent: Cycle A"
    ));
    assert!(has_diagnostic(
        "process/Self Cycle",
        "cyclic inheritance chain"
    ));
    assert!(has_diagnostic(
        "process/Missing Parent Child",
        "missing parent: No Such Parent"
    ));
    assert!(has_diagnostic(
        "process/Ambiguous Child",
        "ambiguous parent: Ambiguous Parent"
    ));
    assert!(has_diagnostic(
        "process/Broken Parent",
        "preset file is not valid JSON"
    ));
    assert!(has_diagnostic(
        "process/Broken Child",
        "missing parent: Broken Parent"
    ));
    let temp_root = dir.path().to_string_lossy();
    assert!(diagnostics.iter().all(|entry| {
        !entry.id.contains(temp_root.as_ref()) && !entry.message.contains(temp_root.as_ref())
    }));
}

#[test]
fn same_name_override_makes_parent_reference_ambiguous_for_other_children() {
    let dir = TempDir::new();
    let bundled = dir.path().join("orca-bundled");
    let user = dir.path().join("orca-user");

    write_json(
        &bundled.join("Qidi.json"),
        &json!({
            "name": "Qidi",
            "process_list": [
                {"name": "Shared Name", "sub_path": "process/Shared Name.json"}
            ]
        }),
    );
    write_preset(
        &bundled,
        "Qidi/process/Shared Name.json",
        json!({
            "type": "process",
            "name": "Shared Name",
            "instantiation": "true",
            "layer_height": "0.2"
        }),
    );
    write_preset(
        &user,
        "process/Shared Name.json",
        json!({
            "type": "process",
            "name": "Shared Name",
            "inherits": "Shared Name",
            "instantiation": "true",
            "layer_height": "0.3"
        }),
    );
    write_preset(
        &user,
        "process/Third Preset.json",
        json!({
            "type": "process",
            "name": "Third Preset",
            "inherits": "Shared Name",
            "instantiation": "true"
        }),
    );

    let index = OrcaIndex::build(&[
        orca_root(PresetOrigin::Bundled, bundled),
        orca_root(PresetOrigin::User, user),
    ]);

    let summaries = index.summaries();
    let summary_names: Vec<&str> = summaries
        .iter()
        .map(|summary| summary.name.as_str())
        .collect();
    assert_eq!(summary_names, vec!["Shared Name", "Shared Name"]);

    let diagnostics = index.diagnostics();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].origin, PresetOrigin::User);
    assert_eq!(diagnostics[0].kind, Some(PresetKind::Process));
    assert_eq!(diagnostics[0].id, "process/Third Preset");
    assert!(
        diagnostics[0]
            .message
            .contains("ambiguous parent: Shared Name")
    );
}

#[test]
fn unsafe_parent_references_are_rejected_without_leaking_values() {
    let dir = TempDir::new();
    let user = dir.path().join("orca-user");

    write_preset(
        &user,
        "process/Path Child.json",
        json!({
            "type": "process",
            "name": "Path Child",
            "inherits": "/Users/alice/private/base",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Url Child.json",
        json!({
            "type": "process",
            "name": "Url Child",
            "inherits": "https://alice:secret-token@example.invalid/base",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "process/Valid Profile.json",
        json!({
            "type": "process",
            "name": "Valid Profile",
            "instantiation": "true"
        }),
    );

    let index = OrcaIndex::build(&[orca_root(PresetOrigin::User, user)]);
    assert_eq!(
        index
            .summaries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Valid Profile"]
    );
    let diagnostics = index.diagnostics();
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "process/Path Child" && entry.message.contains("safe display name")
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "process/Url Child" && entry.message.contains("safe display name")
    }));
    assert!(diagnostics.iter().all(|entry| {
        !entry.id.contains("alice")
            && !entry.message.contains("alice")
            && !entry.message.contains("secret-token")
            && !entry.message.contains("/Users")
            && !entry.message.contains("https://")
    }));
}

#[test]
fn orca_index_satisfies_eq_and_compares_logically() {
    fn assert_eq_trait<T: Eq>() {}
    assert_eq_trait::<OrcaIndex>();

    let dir = TempDir::new();
    let user = dir.path().join("orca-user");
    write_preset(
        &user,
        "process/Base.json",
        json!({
            "type": "process",
            "name": "Base",
            "from": "User",
            "instantiation": "false",
            "speed": 100
        }),
    );
    let roots = [orca_root(PresetOrigin::User, user)];
    let first = OrcaIndex::build(&roots);
    let second = OrcaIndex::build(&roots);
    assert_eq!(first, second);
}
