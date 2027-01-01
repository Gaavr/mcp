mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qidi_mcp::model::{PresetKind, PresetOrigin, PresetSummary, Slicer};
use qidi_mcp::qidi::QidiIndex;
use qidi_mcp::roots::ProfileRoot;
use serde_json::{Value, json};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("qidi-mcp-qidi-test-{}-{id}", std::process::id()));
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

fn qidi_root(origin: PresetOrigin, path: PathBuf) -> ProfileRoot {
    ProfileRoot {
        slicer: Slicer::QidiStudio,
        origin,
        path,
    }
}

fn summary(kind: PresetKind, origin: PresetOrigin, id: &str, name: &str) -> PresetSummary {
    PresetSummary {
        slicer: Slicer::QidiStudio,
        kind,
        origin,
        id: id.to_string(),
        name: name.to_string(),
    }
}

/// Synthetic bundled fixture containing only machine presets for QIDI Studio.
fn write_bundled_machine_fixture(root: &Path) {
    write_json(
        &root.join("Q Series.json"),
        &json!({
            "name": "Q Series",
            "version": "02.07.02.73",
            "machine_model_list": [
                {"name": "Q2C", "sub_path": "machine/Qidi Q2C.json"},
                {"name": "Q2", "sub_path": "machine/Qidi Q2.json"}
            ],
            "machine_list": [
                {"name": "fdm_machine_common", "sub_path": "machine/fdm_machine_common.json"},
                {"name": "fdm_q_common", "sub_path": "machine/fdm_q_common.json"},
                {"name": "Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"},
                {"name": "Q2C 0.4 nozzle", "sub_path": "machine/Qidi Q2C 0.4 nozzle.json"}
            ]
        }),
    );
    write_preset(
        root,
        "Q Series/machine/fdm_machine_common.json",
        json!({
            "type": "machine",
            "name": "fdm_machine_common",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Q Series/machine/fdm_q_common.json",
        json!({
            "type": "machine",
            "name": "fdm_q_common",
            "from": "system",
            "instantiation": "false",
            "inherits": "fdm_machine_common"
        }),
    );
    write_preset(
        root,
        "Q Series/machine/Qidi Q2 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Q2 0.4 nozzle",
            "from": "system",
            "instantiation": "true",
            "inherits": "fdm_q_common",
            "printer_model": "Q2"
        }),
    );
    write_preset(
        root,
        "Q Series/machine/Qidi Q2C 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Q2C 0.4 nozzle",
            "from": "system",
            "instantiation": "true",
            "inherits": "fdm_q_common",
            "printer_model": "Q2C"
        }),
    );
    write_preset(
        root,
        "Q Series/machine/Qidi Q2.json",
        json!({
            "type": "machine_model",
            "name": "Q2",
            "model_id": "QD_Q2"
        }),
    );
    write_preset(
        root,
        "Q Series/machine/Qidi Q2C.json",
        json!({
            "type": "machine_model",
            "name": "Q2C",
            "model_id": "QD_Q2C"
        }),
    );
}

/// Synthetic bundled fixture containing only process presets for QIDI Studio.
fn write_bundled_process_fixture(root: &Path) {
    write_json(
        &root.join("Q Series.json"),
        &json!({
            "name": "Q Series",
            "process_list": [
                {"name": "fdm_process_common", "sub_path": "process/fdm_process_common.json"},
                {"name": "0.20mm Standard @Q2", "sub_path": "process/0.20mm Standard @Q2.json"},
                {"name": "0.20mm Standard @Q2C", "sub_path": "process/0.20mm Standard @Q2C.json"}
            ]
        }),
    );
    write_preset(
        root,
        "Q Series/process/fdm_process_common.json",
        json!({
            "type": "process",
            "name": "fdm_process_common",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "Q Series/process/0.20mm Standard @Q2.json",
        json!({
            "type": "process",
            "name": "0.20mm Standard @Q2",
            "from": "system",
            "instantiation": "true",
            "inherits": "fdm_process_common"
        }),
    );
    write_preset(
        root,
        "Q Series/process/0.20mm Standard @Q2C.json",
        json!({
            "type": "process",
            "name": "0.20mm Standard @Q2C",
            "from": "system",
            "instantiation": "true",
            "inherits": "fdm_process_common"
        }),
    );
}

/// Synthetic bundled fixture containing only filament presets for QIDI Studio.
fn write_bundled_filament_fixture(root: &Path) {
    write_json(
        &root.join("X 4 Series.json"),
        &json!({
            "name": "X 4 Series",
            "filament_list": [
                {"name": "fdm_filament_common", "sub_path": "filament/fdm_filament_common.json"},
                {"name": "QIDI PLA Rapido", "sub_path": "filament/QIDI PLA Rapido.json"},
                {"name": "QIDI PETG", "sub_path": "filament/QIDI PETG.json"}
            ]
        }),
    );
    write_preset(
        root,
        "X 4 Series/filament/fdm_filament_common.json",
        json!({
            "type": "filament",
            "name": "fdm_filament_common",
            "from": "system",
            "instantiation": "false"
        }),
    );
    write_preset(
        root,
        "X 4 Series/filament/QIDI PLA Rapido.json",
        json!({
            "type": "filament",
            "name": "QIDI PLA Rapido@Q2",
            "from": "system",
            "instantiation": "true",
            "inherits": "fdm_filament_common",
            "filament_id": "QFA01"
        }),
    );
    write_preset(
        root,
        "X 4 Series/filament/QIDI PETG.json",
        json!({
            "type": "filament",
            "name": "QIDI PETG@Q2",
            "from": "system",
            "instantiation": "true",
            "inherits": "fdm_filament_common",
            "filament_id": "QFB02"
        }),
    );
}

/// Synthetic user fixture with independent machine, process and filament files.
fn write_user_fixture(root: &Path) {
    write_preset(
        root,
        "machine/Q2 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Q2 0.4 nozzle",
            "from": "User",
            "instantiation": "true",
            "inherits": "Q2 0.4 nozzle"
        }),
    );
    write_preset(
        root,
        "process/My Q2 process.json",
        json!({
            "type": "process",
            "name": "My Q2 process",
            "from": "User",
            "instantiation": "true",
            "inherits": "0.20mm Standard @Q2"
        }),
    );
    write_preset(
        root,
        "filament/My QIDI PLA.json",
        json!({
            "type": "filament",
            "name": "My QIDI PLA",
            "from": "User",
            "instantiation": "true",
            "inherits": "QIDI PLA Rapido@Q2"
        }),
    );
}

#[test]
fn bundled_machine_fixture_indexes_q2_and_q2c_separately() {
    let dir = TempDir::new();
    let root = dir.path().join("qidi-bundled");
    write_bundled_machine_fixture(&root);

    let index = QidiIndex::build(&[qidi_root(PresetOrigin::Bundled, root)]);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );
    assert_eq!(
        index.summaries(),
        vec![
            summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Q Series/machine/Qidi Q2 0.4 nozzle",
                "Q2 0.4 nozzle"
            ),
            summary(
                PresetKind::Machine,
                PresetOrigin::Bundled,
                "Q Series/machine/Qidi Q2C 0.4 nozzle",
                "Q2C 0.4 nozzle"
            ),
        ]
    );

    let q2 = index
        .entries()
        .iter()
        .find(|entry| entry.summary.name == "Q2 0.4 nozzle")
        .expect("Q2 machine preset");
    let q2c = index
        .entries()
        .iter()
        .find(|entry| entry.summary.name == "Q2C 0.4 nozzle")
        .expect("Q2C machine preset");
    assert_ne!(q2.summary.id, q2c.summary.id);

    let base = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "Q Series/machine/fdm_q_common")
        .expect("hidden machine base");
    assert!(!base.selectable);
    assert_eq!(base.inherits.as_deref(), Some("fdm_machine_common"));

    // Machine model definitions are not presets.
    assert!(
        index
            .entries()
            .iter()
            .all(|entry| !entry.summary.id.ends_with("/Qidi Q2")
                && !entry.summary.id.ends_with("/Qidi Q2C"))
    );
    assert!(
        index
            .entries()
            .iter()
            .all(|entry| entry.summary.slicer == Slicer::QidiStudio)
    );
}

#[test]
fn bundled_process_fixture_indexes_process_presets() {
    let dir = TempDir::new();
    let root = dir.path().join("qidi-bundled");
    write_bundled_process_fixture(&root);

    let index = QidiIndex::build(&[qidi_root(PresetOrigin::Bundled, root)]);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );
    assert_eq!(
        index.summaries(),
        vec![
            summary(
                PresetKind::Process,
                PresetOrigin::Bundled,
                "Q Series/process/0.20mm Standard @Q2",
                "0.20mm Standard @Q2"
            ),
            summary(
                PresetKind::Process,
                PresetOrigin::Bundled,
                "Q Series/process/0.20mm Standard @Q2C",
                "0.20mm Standard @Q2C"
            ),
        ]
    );

    let base = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "Q Series/process/fdm_process_common")
        .expect("hidden process base");
    assert!(!base.selectable);
    assert_eq!(base.summary.kind, PresetKind::Process);
}

#[test]
fn bundled_filament_fixture_indexes_filament_presets() {
    let dir = TempDir::new();
    let root = dir.path().join("qidi-bundled");
    write_bundled_filament_fixture(&root);

    let index = QidiIndex::build(&[qidi_root(PresetOrigin::Bundled, root)]);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );
    assert_eq!(
        index.summaries(),
        vec![
            summary(
                PresetKind::Filament,
                PresetOrigin::Bundled,
                "X 4 Series/filament/QIDI PETG",
                "QIDI PETG@Q2"
            ),
            summary(
                PresetKind::Filament,
                PresetOrigin::Bundled,
                "X 4 Series/filament/QIDI PLA Rapido",
                "QIDI PLA Rapido@Q2"
            ),
        ]
    );

    let base = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "X 4 Series/filament/fdm_filament_common")
        .expect("hidden filament base");
    assert!(!base.selectable);
    assert_eq!(base.summary.kind, PresetKind::Filament);
}

#[test]
fn bundled_and_user_fixtures_preserve_origin_kind_and_same_names() {
    let dir = TempDir::new();
    let bundled_machine = dir.path().join("qidi-bundled-machine");
    let bundled_process = dir.path().join("qidi-bundled-process");
    let bundled_filament = dir.path().join("qidi-bundled-filament");
    let user = dir.path().join("qidi-user");
    write_bundled_machine_fixture(&bundled_machine);
    write_bundled_process_fixture(&bundled_process);
    write_bundled_filament_fixture(&bundled_filament);
    write_user_fixture(&user);

    let index = QidiIndex::build(&[
        qidi_root(PresetOrigin::Bundled, bundled_machine),
        qidi_root(PresetOrigin::Bundled, bundled_process),
        qidi_root(PresetOrigin::Bundled, bundled_filament),
        qidi_root(PresetOrigin::User, user),
    ]);
    assert!(
        index.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        index.diagnostics()
    );

    let summaries = index.summaries();
    let same_name: Vec<&PresetSummary> = summaries
        .iter()
        .filter(|entry| entry.name == "Q2 0.4 nozzle")
        .collect();
    assert_eq!(same_name.len(), 2);
    assert_eq!(same_name[0].origin, PresetOrigin::Bundled);
    assert_eq!(same_name[1].origin, PresetOrigin::User);
    assert_ne!(same_name[0].id, same_name[1].id);

    assert!(summaries.contains(&summary(
        PresetKind::Machine,
        PresetOrigin::User,
        "machine/Q2 0.4 nozzle",
        "Q2 0.4 nozzle"
    )));
    assert!(summaries.contains(&summary(
        PresetKind::Process,
        PresetOrigin::User,
        "process/My Q2 process",
        "My Q2 process"
    )));
    assert!(summaries.contains(&summary(
        PresetKind::Filament,
        PresetOrigin::User,
        "filament/My QIDI PLA",
        "My QIDI PLA"
    )));

    let user_filament = index
        .entries()
        .iter()
        .find(|entry| entry.summary.id == "filament/My QIDI PLA")
        .expect("user filament preset");
    assert_eq!(
        user_filament.inherits.as_deref(),
        Some("QIDI PLA Rapido@Q2")
    );
    assert!(
        summaries
            .iter()
            .all(|entry| entry.slicer == Slicer::QidiStudio)
    );
}

#[test]
fn invalid_sources_are_isolated_and_diagnostics_hide_absolute_paths() {
    let dir = TempDir::new();
    let bundled = dir.path().join("qidi-bundled");
    let user = dir.path().join("qidi-user");

    write(&bundled.join("Broken.json"), "{not json");
    write_json(
        &bundled.join("Q Series.json"),
        &json!({
            "name": "Q Series",
            "machine_list": [
                {"name": "Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"},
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
        "Q Series/machine/Qidi Q2 0.4 nozzle.json",
        json!({
            "type": "machine",
            "name": "Q2 0.4 nozzle",
            "instantiation": "true"
        }),
    );
    write(
        &bundled.join("Q Series/machine/Broken Machine.json"),
        "{not json",
    );
    write_preset(
        &bundled,
        "Q Series/machine/Wrong Kind.json",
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
            "instantiation": "true"
        }),
    );
    write(&user.join("process/Broken User.json"), "{not json");
    write_preset(
        &user,
        "filament/No Name.json",
        json!({"type": "filament", "instantiation": "true"}),
    );

    let index = QidiIndex::build(&[
        qidi_root(PresetOrigin::Bundled, bundled.clone()),
        qidi_root(PresetOrigin::User, user.clone()),
    ]);

    let ids: Vec<&str> = index
        .entries()
        .iter()
        .map(|entry| entry.summary.id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["Q Series/machine/Qidi Q2 0.4 nozzle", "machine/Valid User"]
    );

    let diagnostics = index.diagnostics();
    assert!(
        diagnostics
            .iter()
            .any(|entry| entry.id == "Broken" && entry.message == "vendor index is not valid JSON")
    );
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Q Series/machine/Missing Machine" && entry.message == "preset file is missing"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Q Series/machine/Broken Machine"
            && entry.message == "preset file is not valid JSON"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Q Series/machine/Wrong Kind"
            && entry.message == "preset type does not match its location"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Q Series/machine" && entry.message == "preset path is not a safe relative path"
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "Q Series" && entry.message == "process_list must be a JSON list"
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
fn ignores_orca_slicer_roots() {
    let dir = TempDir::new();
    let root = dir.path().join("orca-profiles");
    write_json(
        &root.join("Q Series.json"),
        &json!({
            "name": "Q Series",
            "machine_list": [
                {"name": "Q2 0.4 nozzle", "sub_path": "machine/Qidi Q2 0.4 nozzle.json"}
            ]
        }),
    );
    write_preset(
        &root,
        "Q Series/machine/Qidi Q2 0.4 nozzle.json",
        json!({"type": "machine", "name": "Q2 0.4 nozzle", "instantiation": "true"}),
    );

    let index = QidiIndex::build(&[ProfileRoot {
        slicer: Slicer::OrcaSlicer,
        origin: PresetOrigin::Bundled,
        path: root,
    }]);
    assert!(index.entries().is_empty());
    assert!(index.diagnostics().is_empty());
}

#[test]
fn inheritance_resolves_shared_hidden_bases_and_isolates_broken_chains() {
    let dir = TempDir::new();
    let bundled = dir.path().join("qidi-bundled");
    let user = dir.path().join("qidi-user");

    write_json(
        &bundled.join("Q Series.json"),
        &json!({
            "name": "Q Series",
            "machine_list": [
                {"name": "Shared Base", "sub_path": "machine/Shared Base.json"},
                {"name": "Child One", "sub_path": "machine/Child One.json"},
                {"name": "Child Two", "sub_path": "machine/Child Two.json"}
            ]
        }),
    );
    write_preset(
        &bundled,
        "Q Series/machine/Shared Base.json",
        json!({
            "type": "machine",
            "name": "Shared Base",
            "instantiation": "false",
            "printer_model": "Q2"
        }),
    );
    write_preset(
        &bundled,
        "Q Series/machine/Child One.json",
        json!({
            "type": "machine",
            "name": "Child One",
            "inherits": "Shared Base",
            "instantiation": "true"
        }),
    );
    write_preset(
        &bundled,
        "Q Series/machine/Child Two.json",
        json!({
            "type": "machine",
            "name": "Child Two",
            "inherits": "Shared Base",
            "instantiation": "true"
        }),
    );

    write_preset(
        &user,
        "machine/Cycle A.json",
        json!({
            "type": "machine",
            "name": "Cycle A",
            "inherits": "Cycle B",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "machine/Cycle B.json",
        json!({
            "type": "machine",
            "name": "Cycle B",
            "inherits": "Cycle A",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "machine/Missing Parent Child.json",
        json!({
            "type": "machine",
            "name": "Missing Parent Child",
            "inherits": "No Such Parent",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "machine/one/Ambiguous Parent.json",
        json!({
            "type": "machine",
            "name": "Ambiguous Parent",
            "instantiation": "false"
        }),
    );
    write_preset(
        &user,
        "machine/two/Ambiguous Parent.json",
        json!({
            "type": "machine",
            "name": "Ambiguous Parent",
            "instantiation": "false"
        }),
    );
    write_preset(
        &user,
        "machine/Ambiguous Child.json",
        json!({
            "type": "machine",
            "name": "Ambiguous Child",
            "inherits": "Ambiguous Parent",
            "instantiation": "true"
        }),
    );
    write(&user.join("machine/Broken.json"), "{not json");
    write_preset(
        &user,
        "machine/Valid User.json",
        json!({
            "type": "machine",
            "name": "Valid User",
            "inherits": "Child One",
            "instantiation": "true"
        }),
    );

    let index = QidiIndex::build(&[
        qidi_root(PresetOrigin::Bundled, bundled),
        qidi_root(PresetOrigin::User, user),
    ]);

    let summaries = index.summaries();
    let summary_names: Vec<&str> = summaries
        .iter()
        .map(|summary| summary.name.as_str())
        .collect();
    assert_eq!(summary_names, vec!["Child One", "Child Two", "Valid User"]);

    let diagnostics = index.diagnostics();
    let has_diagnostic = |id: &str, contains: &str| {
        diagnostics
            .iter()
            .any(|entry| entry.id == id && entry.message.contains(contains))
    };
    assert!(has_diagnostic(
        "machine/Cycle A",
        "cyclic inheritance chain"
    ));
    assert!(has_diagnostic(
        "machine/Cycle B",
        "cyclic inheritance chain"
    ));
    assert!(has_diagnostic(
        "machine/Missing Parent Child",
        "missing parent: No Such Parent"
    ));
    assert!(has_diagnostic(
        "machine/Ambiguous Child",
        "ambiguous parent: Ambiguous Parent"
    ));
    assert!(has_diagnostic(
        "machine/Broken",
        "preset file is not valid JSON"
    ));
    let temp_root = dir.path().to_string_lossy();
    assert!(diagnostics.iter().all(|entry| {
        !entry.id.contains(temp_root.as_ref()) && !entry.message.contains(temp_root.as_ref())
    }));
}

#[test]
fn unsafe_parent_references_are_rejected_without_leaking_values() {
    let dir = TempDir::new();
    let user = dir.path().join("qidi-user");

    write_preset(
        &user,
        "machine/Path Child.json",
        json!({
            "type": "machine",
            "name": "Path Child",
            "inherits": "/Users/alice/private/base",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "machine/Url Child.json",
        json!({
            "type": "machine",
            "name": "Url Child",
            "inherits": "https://alice:secret-token@example.invalid/base",
            "instantiation": "true"
        }),
    );
    write_preset(
        &user,
        "machine/Valid User.json",
        json!({
            "type": "machine",
            "name": "Valid User",
            "instantiation": "true"
        }),
    );

    let index = QidiIndex::build(&[qidi_root(PresetOrigin::User, user)]);
    assert_eq!(
        index
            .summaries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Valid User"]
    );
    let diagnostics = index.diagnostics();
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "machine/Path Child" && entry.message.contains("safe display name")
    }));
    assert!(diagnostics.iter().any(|entry| {
        entry.id == "machine/Url Child" && entry.message.contains("safe display name")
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
fn qidi_index_satisfies_eq_and_compares_logically() {
    fn assert_eq_trait<T: Eq>() {}
    assert_eq_trait::<QidiIndex>();

    let dir = TempDir::new();
    let user = dir.path().join("qidi-user");
    write_preset(
        &user,
        "machine/Base.json",
        json!({
            "type": "machine",
            "name": "Base",
            "from": "User",
            "instantiation": "false",
            "speed": 100
        }),
    );
    let roots = [qidi_root(PresetOrigin::User, user)];
    let first = QidiIndex::build(&roots);
    let second = QidiIndex::build(&roots);
    assert_eq!(first, second);
}
