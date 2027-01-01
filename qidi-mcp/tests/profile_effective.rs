use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qidi_mcp::comparison::diff_values;
use qidi_mcp::config::{ConfigFile, ProfileConfig};
use qidi_mcp::model::{DifferenceState, Error, PresetKind, PresetOrigin, ProfileSelector, Slicer};
use qidi_mcp::profiles::{resolve_effective_preset, resolve_effective_preset_from_roots};
use qidi_mcp::roots::{Platform, ProfileRoot, RootEnvironment};
use serde_json::{Value, json};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "qidi-mcp-effective-test-{}-{id}",
            std::process::id()
        ));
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

fn write_preset(root: &Path, relative: &str, value: &Value) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, value.to_string()).expect("write preset");
}

fn write_raw(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(path, contents).expect("write fixture");
}

fn process_selector(id: &str) -> ProfileSelector {
    ProfileSelector {
        slicer: Slicer::OrcaSlicer,
        kind: PresetKind::Process,
        origin: Some(PresetOrigin::User),
        id: id.to_string(),
    }
}

fn user_root(path: PathBuf) -> ProfileRoot {
    ProfileRoot {
        slicer: Slicer::OrcaSlicer,
        origin: PresetOrigin::User,
        path,
    }
}

#[test]
fn effective_preset_merges_validated_chain_from_base_to_child() {
    let dir = TempDir::new();
    let root = dir.path().join("orca-user");
    write_preset(
        &root,
        "process/Base.json",
        &json!({
            "type": "process",
            "name": "Base",
            "from": "User",
            "inherits": null,
            "instantiation": "false",
            "setting_id": "base-setting",
            "filament_id": "base-filament",
            "speed": 100,
            "layers": { "count": 3, "meta": { "name": "nested-base" } },
            "array": [1, 2],
            "explicit_null": null,
            "unknown": "base"
        }),
    );
    write_preset(
        &root,
        "process/Middle.json",
        &json!({
            "type": "process",
            "name": "Middle",
            "from": "User",
            "inherits": "Base",
            "layers": { "count": 4 },
            "unknown": "middle"
        }),
    );
    write_preset(
        &root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Child",
            "from": "User",
            "inherits": "Middle",
            "speed": 200,
            "array": [3],
            "added": null,
            "layers": { "pattern": "lines", "meta": { "name": "child-nested" } }
        }),
    );

    let roots = [user_root(root)];
    let resolved = resolve_effective_preset_from_roots(&roots, &process_selector("process/Child"))
        .expect("validated chain resolves effective values");

    assert_eq!(resolved.summary.name, "Child");
    assert_eq!(resolved.summary.origin, PresetOrigin::User);
    assert_eq!(resolved.summary.slicer, Slicer::OrcaSlicer);
    assert_eq!(
        resolved.values,
        json!({
            "speed": 200,
            "layers": {
                "count": 4,
                "pattern": "lines",
                "meta": { "name": "child-nested" }
            },
            "array": [3],
            "explicit_null": null,
            "added": null,
            "unknown": "middle"
        })
    );
    let object = resolved.values.as_object().expect("effective object");
    for metadata in [
        "type",
        "name",
        "from",
        "inherits",
        "instantiation",
        "setting_id",
        "filament_id",
    ] {
        assert!(
            !object.contains_key(metadata),
            "top-level metadata key must be excluded: {metadata}"
        );
    }
}

#[test]
fn validation_failure_yields_no_effective_values() {
    let dir = TempDir::new();
    let root = dir.path().join("orca-user");
    write_preset(
        &root,
        "process/Broken.json",
        &json!({
            "type": "process",
            "name": "Broken",
            "from": "User",
            "inherits": "Missing Parent",
            "speed": 100
        }),
    );
    let roots = [user_root(root)];

    let error = resolve_effective_preset_from_roots(&roots, &process_selector("process/Broken"))
        .expect_err("broken inheritance chain must not produce merged values");

    assert!(matches!(&error, Error::Preset { .. }));
    assert!(error.message().contains("missing parent"));
    assert!(!error.message().contains(&dir.path().display().to_string()));
}

#[test]
fn selected_preset_reports_inheritance_failure_despite_duplicate_identity_diagnostic() {
    let dir = TempDir::new();
    let first_root = dir.path().join("orca-user-one");
    let second_root = dir.path().join("orca-user-two");
    write_preset(
        &first_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Child",
            "from": "User",
            "inherits": "Missing Parent",
            "speed": 100
        }),
    );
    write_preset(
        &second_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Hidden",
            "from": "User",
            "instantiation": "false",
            "speed": 50
        }),
    );
    let orders = [
        [
            user_root(first_root.clone()),
            user_root(second_root.clone()),
        ],
        [
            user_root(second_root.clone()),
            user_root(first_root.clone()),
        ],
    ];

    for roots in &orders {
        let error = resolve_effective_preset_from_roots(roots, &process_selector("process/Child"))
            .expect_err("broken selected preset must fail");
        assert!(matches!(&error, Error::Preset { .. }));
        assert!(
            error.message().contains("missing parent"),
            "unexpected message: {}",
            error.message()
        );
        assert!(!error.message().contains("duplicate preset identity"));
        assert!(!error.message().contains(&dir.path().display().to_string()));
    }
}

#[test]
fn selected_preset_reports_inheritance_failure_despite_invalid_json_diagnostic() {
    let dir = TempDir::new();
    let first_root = dir.path().join("orca-user-one");
    let second_root = dir.path().join("orca-user-two");
    write_preset(
        &first_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Child",
            "from": "User",
            "inherits": "Missing Parent",
            "speed": 100
        }),
    );
    write_raw(&second_root, "process/Child.json", "{ not valid json");
    let orders = [
        [
            user_root(first_root.clone()),
            user_root(second_root.clone()),
        ],
        [
            user_root(second_root.clone()),
            user_root(first_root.clone()),
        ],
    ];

    for roots in &orders {
        let error = resolve_effective_preset_from_roots(roots, &process_selector("process/Child"))
            .expect_err("broken selected preset must fail");
        assert!(matches!(&error, Error::Preset { .. }));
        assert!(
            error.message().contains("missing parent"),
            "unexpected message: {}",
            error.message()
        );
        assert!(!error.message().contains("not valid JSON"));
        assert!(!error.message().contains(&dir.path().display().to_string()));
    }
}

#[test]
fn unique_selectable_duplicate_reports_inheritance_failure_regardless_of_root_order() {
    let dir = TempDir::new();
    let first_root = dir.path().join("orca-user-one");
    let second_root = dir.path().join("orca-user-two");
    write_preset(
        &first_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Hidden",
            "from": "User",
            "instantiation": "false",
            "speed": 50
        }),
    );
    write_preset(
        &second_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Dropped",
            "from": "User",
            "inherits": "Missing Parent",
            "speed": 100
        }),
    );
    let orders = [
        [
            user_root(first_root.clone()),
            user_root(second_root.clone()),
        ],
        [
            user_root(second_root.clone()),
            user_root(first_root.clone()),
        ],
    ];

    for roots in &orders {
        let error = resolve_effective_preset_from_roots(roots, &process_selector("process/Child"))
            .expect_err("broken unique selectable candidate must fail");
        assert!(matches!(&error, Error::Preset { .. }));
        assert!(
            error.message().contains("missing parent"),
            "unexpected message: {}",
            error.message()
        );
        assert!(!error.message().contains("duplicate preset identity"));
        assert!(!error.message().contains(&dir.path().display().to_string()));
    }
}

#[test]
fn unique_selectable_duplicate_merges_own_values_regardless_of_root_order() {
    let dir = TempDir::new();
    let first_root = dir.path().join("orca-user-one");
    let second_root = dir.path().join("orca-user-two");
    write_preset(
        &first_root,
        "process/Shared.json",
        &json!({
            "type": "process",
            "name": "Shared",
            "from": "User",
            "instantiation": "false",
            "speed": 50
        }),
    );
    write_preset(
        &second_root,
        "process/Shared.json",
        &json!({
            "type": "process",
            "name": "Shared",
            "from": "User",
            "instantiation": "true",
            "speed": 999
        }),
    );
    let orders = [
        [
            user_root(first_root.clone()),
            user_root(second_root.clone()),
        ],
        [
            user_root(second_root.clone()),
            user_root(first_root.clone()),
        ],
    ];

    for roots in &orders {
        let resolved =
            resolve_effective_preset_from_roots(roots, &process_selector("process/Shared"))
                .expect("unique selectable candidate resolves its own values");
        assert_eq!(resolved.summary.name, "Shared");
        assert_eq!(resolved.values, json!({ "speed": 999 }));
    }
}

#[test]
fn unique_selectable_duplicate_resolves_despite_broken_hidden_duplicate_regardless_of_root_order() {
    let dir = TempDir::new();
    let first_root = dir.path().join("orca-user-one");
    let second_root = dir.path().join("orca-user-two");
    write_preset(
        &first_root,
        "process/Shared.json",
        &json!({
            "type": "process",
            "name": "Shared",
            "from": "User",
            "inherits": "Missing Parent",
            "instantiation": "false",
            "speed": 50
        }),
    );
    write_preset(
        &second_root,
        "process/Shared.json",
        &json!({
            "type": "process",
            "name": "Shared",
            "from": "User",
            "instantiation": "true",
            "speed": 999
        }),
    );
    let orders = [
        [
            user_root(first_root.clone()),
            user_root(second_root.clone()),
        ],
        [
            user_root(second_root.clone()),
            user_root(first_root.clone()),
        ],
    ];

    for roots in &orders {
        let resolved =
            resolve_effective_preset_from_roots(roots, &process_selector("process/Shared"))
                .expect("broken hidden duplicate must not hide the selectable candidate");
        assert_eq!(resolved.summary.name, "Shared");
        assert_eq!(resolved.values, json!({ "speed": 999 }));
    }
}

#[test]
fn duplicate_parent_identity_is_ambiguous_regardless_of_root_order() {
    let dir = TempDir::new();
    let first_root = dir.path().join("orca-user-one");
    let second_root = dir.path().join("orca-user-two");
    write_preset(
        &first_root,
        "process/Parent.json",
        &json!({
            "type": "process",
            "name": "Parent",
            "from": "User",
            "instantiation": "false",
            "speed": 10
        }),
    );
    write_preset(
        &first_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Child",
            "from": "User",
            "inherits": "Parent",
            "speed": 100
        }),
    );
    write_preset(
        &second_root,
        "process/Parent.json",
        &json!({
            "type": "process",
            "name": "Parent",
            "from": "User",
            "instantiation": "false",
            "speed": 20
        }),
    );
    let orders = [
        [
            user_root(first_root.clone()),
            user_root(second_root.clone()),
        ],
        [
            user_root(second_root.clone()),
            user_root(first_root.clone()),
        ],
    ];

    for roots in &orders {
        let error = resolve_effective_preset_from_roots(roots, &process_selector("process/Child"))
            .expect_err("duplicate parent identity must not silently select one parent");
        assert!(matches!(&error, Error::Preset { .. }));
        assert!(
            error.message().contains("ambiguous parent: Parent"),
            "unexpected message: {}",
            error.message()
        );
        assert!(!error.message().contains(&dir.path().display().to_string()));
    }
}

fn toml_paths(paths: &[&Path]) -> String {
    paths
        .iter()
        .map(|path| format!("\"{}\"", path.display()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn synthetic_profile_config(
    dir: &Path,
    qidi_roots: &[&Path],
    orca_roots: &[&Path],
) -> ProfileConfig {
    assert!(
        !qidi_roots.is_empty() && !orca_roots.is_empty(),
        "synthetic configuration requires non-empty explicit roots for both slicers"
    );
    for path in qidi_roots.iter().chain(orca_roots) {
        assert!(
            path.is_dir(),
            "configured root must exist: {}",
            path.display()
        );
    }
    let contents = format!(
        "[profiles]\nqidi_studio_roots = [{}]\norca_slicer_roots = [{}]\n",
        toml_paths(qidi_roots),
        toml_paths(orca_roots)
    );
    let config_path = dir.join("synthetic-qidic.toml");
    fs::write(&config_path, contents).expect("write synthetic configuration");
    ConfigFile::new(&config_path)
        .profiles()
        .expect("valid synthetic profile configuration")
}

fn synthetic_env(dir: &Path) -> RootEnvironment {
    let home = dir.join("synthetic-home");
    let xdg = dir.join("synthetic-xdg");
    fs::create_dir_all(&home).expect("create synthetic home");
    fs::create_dir_all(&xdg).expect("create synthetic xdg config home");
    RootEnvironment {
        platform: Platform::Linux,
        home,
        xdg_config_home: Some(xdg),
        applications_dir: dir.join("synthetic-applications"),
        system_data_dirs: Vec::new(),
    }
}

fn filament_selector(id: &str) -> ProfileSelector {
    ProfileSelector {
        slicer: Slicer::OrcaSlicer,
        kind: PresetKind::Filament,
        origin: Some(PresetOrigin::User),
        id: id.to_string(),
    }
}

#[test]
fn synthetic_config_merges_three_level_chain_with_child_precedence() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_preset(
        &orca_root,
        "process/Base.json",
        &json!({
            "type": "process",
            "name": "Base",
            "from": "User",
            "inherits": null,
            "instantiation": "false",
            "setting_id": "base-setting",
            "filament_id": "base-filament",
            "speed": 100,
            "base_only": "grandparent-survivor",
            "layers": {
                "count": 3,
                "pattern": "base-pattern",
                "nested": {
                    "keep": "grandparent",
                    "base": true,
                    "name": "nested-name-base"
                }
            },
            "unknown": {
                "base": 1,
                "overridden": "base"
            }
        }),
    );
    write_preset(
        &orca_root,
        "process/Middle.json",
        &json!({
            "type": "process",
            "name": "Middle",
            "from": "User",
            "inherits": "Base",
            "instantiation": "true",
            "setting_id": "middle-setting",
            "filament_id": "middle-filament",
            "speed": 150,
            "layers": {
                "count": 4,
                "nested": {
                    "keep": "middle-override",
                    "name": "nested-name-middle"
                }
            },
            "unknown": {
                "middle": 2,
                "overridden": "middle"
            }
        }),
    );
    write_preset(
        &orca_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Child",
            "from": "User",
            "inherits": "Middle",
            "instantiation": "true",
            "setting_id": "child-setting",
            "filament_id": "child-filament",
            "speed": 200,
            "child_only": "child-value",
            "layers": {
                "pattern": "child-pattern",
                "nested": {
                    "child": "added",
                    "name": "nested-name-child"
                }
            },
            "unknown": {
                "child": 3
            }
        }),
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    let env = synthetic_env(dir.path());
    let resolved = resolve_effective_preset(&profiles, &env, &process_selector("process/Child"))
        .expect("three-level chain resolves through synthetic configuration");

    assert_eq!(resolved.summary.name, "Child");
    assert_eq!(
        resolved.values,
        json!({
            "speed": 200,
            "base_only": "grandparent-survivor",
            "child_only": "child-value",
            "layers": {
                "count": 4,
                "pattern": "child-pattern",
                "nested": {
                    "keep": "middle-override",
                    "base": true,
                    "child": "added",
                    "name": "nested-name-child"
                }
            },
            "unknown": {
                "base": 1,
                "middle": 2,
                "overridden": "middle",
                "child": 3
            }
        })
    );
    let object = resolved.values.as_object().expect("effective object");
    for metadata in [
        "type",
        "name",
        "from",
        "inherits",
        "instantiation",
        "setting_id",
        "filament_id",
    ] {
        assert!(
            !object.contains_key(metadata),
            "top-level metadata key must be excluded: {metadata}"
        );
    }
    assert!(
        object
            .get("layers")
            .and_then(Value::as_object)
            .and_then(|layers| layers.get("nested"))
            .and_then(Value::as_object)
            .is_some_and(|nested| nested.contains_key("name")),
        "nested keys sharing metadata names remain ordinary values"
    );
}

#[test]
fn shared_filament_library_in_second_orca_root_participates_in_comparison() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_primary = dir.path().join("orca-user-primary");
    let orca_library = dir.path().join("orca-user-library");

    write_preset(
        &qidi_root,
        "filament/Reference Filament.json",
        &json!({
            "type": "filament",
            "name": "Reference Filament",
            "from": "User",
            "instantiation": "true",
            "setting_id": "reference-setting",
            "filament_id": "reference-filament",
            "temperature": 205,
            "library_only": "reference-value",
            "cooling": { "fan": 80, "layer": 3 }
        }),
    );
    write_preset(
        &orca_primary,
        "filament/My PLA.json",
        &json!({
            "type": "filament",
            "name": "My PLA",
            "from": "User",
            "inherits": "Library PLA",
            "instantiation": "true",
            "setting_id": "my-pla-setting",
            "filament_id": "my-pla-filament",
            "temperature": 205,
            "cooling": { "fan": 80 }
        }),
    );
    write_preset(
        &orca_library,
        "filament/Library PLA.json",
        &json!({
            "type": "filament",
            "name": "Library PLA",
            "from": "system",
            "instantiation": "false",
            "setting_id": "library-setting",
            "filament_id": "library-filament",
            "temperature": 215,
            "library_only": "library-base-value",
            "cooling": { "fan": 100, "layer": 2 }
        }),
    );

    let profiles = synthetic_profile_config(
        dir.path(),
        &[qidi_root.as_path()],
        &[orca_primary.as_path(), orca_library.as_path()],
    );
    assert_eq!(profiles.qidi_studio_roots().len(), 1);
    assert_eq!(profiles.orca_slicer_roots().len(), 2);
    let env = synthetic_env(dir.path());

    let selected = resolve_effective_preset(&profiles, &env, &filament_selector("filament/My PLA"))
        .expect("filament parent resolves from the second configured OrcaSlicer root");
    assert_eq!(
        selected.values,
        json!({
            "temperature": 205,
            "library_only": "library-base-value",
            "cooling": { "fan": 80, "layer": 2 }
        })
    );
    let selected_object = selected.values.as_object().expect("effective object");
    for metadata in [
        "type",
        "name",
        "from",
        "inherits",
        "instantiation",
        "setting_id",
        "filament_id",
    ] {
        assert!(
            !selected_object.contains_key(metadata),
            "top-level metadata key must be excluded: {metadata}"
        );
    }

    let reference = resolve_effective_preset(
        &profiles,
        &env,
        &ProfileSelector {
            slicer: Slicer::QidiStudio,
            kind: PresetKind::Filament,
            origin: Some(PresetOrigin::User),
            id: "filament/Reference Filament".to_string(),
        },
    )
    .expect("QIDI Studio reference filament resolves");
    let differences = diff_values(&selected.values, &reference.values);

    assert_eq!(differences.len(), 2);
    assert_eq!(differences[0].path, vec!["cooling", "layer"]);
    assert_eq!(differences[0].left.state, DifferenceState::Value);
    assert_eq!(differences[0].left.value, json!(2));
    assert_eq!(differences[0].right.state, DifferenceState::Value);
    assert_eq!(differences[0].right.value, json!(3));
    assert_eq!(differences[1].path, vec!["library_only"]);
    assert_eq!(differences[1].left.state, DifferenceState::Value);
    assert_eq!(differences[1].left.value, json!("library-base-value"));
    assert_eq!(differences[1].right.state, DifferenceState::Value);
    assert_eq!(differences[1].right.value, json!("reference-value"));
}

#[test]
fn synthetic_config_merges_null_and_array_semantics() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_preset(
        &orca_root,
        "process/Base.json",
        &json!({
            "type": "process",
            "name": "Base",
            "from": "User",
            "inherits": null,
            "instantiation": "false",
            "setting_id": "base-setting",
            "filament_id": "base-filament",
            "replaced_by_null": "inherited-value",
            "inherited_null": null,
            "array_replaced": ["base-one", "base-two"],
            "array_of_objects": [
                { "keep": 1, "only_base": 2 },
                { "second": 3 }
            ],
            "array_emptied": [1, 2, 3],
            "nested": {
                "kept": "nested-inherited",
                "replaced_by_null": "nested-value",
                "inherited_null": null,
                "array": [{ "one": 1, "keep": "base" }]
            }
        }),
    );
    write_preset(
        &orca_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Child",
            "from": "User",
            "inherits": "Base",
            "replaced_by_null": null,
            "array_replaced": ["child-only"],
            "array_of_objects": [{ "keep": 9 }],
            "array_emptied": [],
            "nested": {
                "replaced_by_null": null,
                "array": [{ "two": 2 }]
            }
        }),
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    let env = synthetic_env(dir.path());
    let resolved = resolve_effective_preset(&profiles, &env, &process_selector("process/Child"))
        .expect("validated chain resolves null and array semantics");

    assert_eq!(
        resolved.values,
        json!({
            "replaced_by_null": null,
            "inherited_null": null,
            "array_replaced": ["child-only"],
            "array_of_objects": [{ "keep": 9 }],
            "array_emptied": [],
            "nested": {
                "kept": "nested-inherited",
                "replaced_by_null": null,
                "inherited_null": null,
                "array": [{ "two": 2 }]
            }
        })
    );
    let object = resolved.values.as_object().expect("effective object");
    assert!(
        !object.contains_key("never_present"),
        "a key absent from the whole chain stays missing"
    );
    assert_eq!(object["replaced_by_null"], Value::Null);
    assert_eq!(object["inherited_null"], Value::Null);
    assert_eq!(
        object["array_replaced"],
        json!(["child-only"]),
        "child arrays replace inherited arrays without concatenation"
    );
    assert_eq!(
        object["array_of_objects"],
        json!([{ "keep": 9 }]),
        "child arrays replace inherited arrays without element merging"
    );
    assert_eq!(
        object["array_emptied"],
        json!([]),
        "empty child array overrides inherited array"
    );
}

#[test]
fn synthetic_config_preserves_array_order_for_comparison() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    write_preset(
        &orca_root,
        "process/Base.json",
        &json!({
            "type": "process",
            "name": "Base",
            "from": "User",
            "inherits": null,
            "ordered": ["first", "second", "third"],
            "object_items": [{ "a": 1, "b": 2 }],
            "empty_list": []
        }),
    );
    write_preset(
        &orca_root,
        "process/Child.json",
        &json!({
            "type": "process",
            "name": "Child",
            "from": "User",
            "inherits": "Base",
            "ordered": ["third", "second", "first"],
            "object_items": [{ "b": 2, "a": 1 }]
        }),
    );
    write_preset(
        &qidi_root,
        "process/Reference.json",
        &json!({
            "type": "process",
            "name": "Reference",
            "from": "User",
            "inherits": null,
            "ordered": ["third", "second", "first"],
            "object_items": [{ "a": 1, "b": 2 }],
            "empty_list": []
        }),
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    let env = synthetic_env(dir.path());
    let base = resolve_effective_preset(&profiles, &env, &process_selector("process/Base"))
        .expect("base resolves");
    let child = resolve_effective_preset(&profiles, &env, &process_selector("process/Child"))
        .expect("child resolves");
    let reference = resolve_effective_preset(
        &profiles,
        &env,
        &ProfileSelector {
            slicer: Slicer::QidiStudio,
            kind: PresetKind::Process,
            origin: Some(PresetOrigin::User),
            id: "process/Reference".to_string(),
        },
    )
    .expect("QIDI Studio reference resolves");

    assert_eq!(base.values["ordered"], json!(["first", "second", "third"]));
    assert_eq!(child.values["ordered"], json!(["third", "second", "first"]));
    assert!(
        diff_values(&child.values, &reference.values).is_empty(),
        "equal arrays in the same order compare equal despite different object key order"
    );

    let differences = diff_values(&base.values, &reference.values);
    assert_eq!(differences.len(), 1);
    assert_eq!(differences[0].path, vec!["ordered"]);
    assert_eq!(
        differences[0].left.value,
        json!(["first", "second", "third"])
    );
    assert_eq!(
        differences[0].right.value,
        json!(["third", "second", "first"])
    );
}

#[test]
fn synthetic_config_overridden_parents_with_different_raw_files_yield_zero_differences() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_preset(
        &orca_root,
        "process/Parent A.json",
        &json!({
            "type": "process",
            "name": "Parent A",
            "from": "User",
            "inherits": null,
            "instantiation": "false",
            "setting_id": "parent-a-setting",
            "speed": 100,
            "parent_only": "parent-a-only",
            "nested": {
                "kept": "shared-value",
                "overridden": "parent-a-value",
                "meta": { "name": "parent-a-nested" }
            },
            "array_value": ["parent-a"]
        }),
    );
    write_preset(
        &orca_root,
        "process/Parent B.json",
        &json!({
            "type": "process",
            "name": "Parent B",
            "from": "User",
            "inherits": null,
            "instantiation": "false",
            "setting_id": "parent-b-setting",
            "speed": 900,
            "parent_only": "parent-b-only",
            "nested": {
                "kept": "shared-value",
                "overridden": "parent-b-value",
                "meta": { "name": "parent-b-nested" }
            },
            "array_value": ["parent-b", "second"]
        }),
    );
    write_preset(
        &orca_root,
        "process/Left Child.json",
        &json!({
            "type": "process",
            "name": "Left Child",
            "from": "User",
            "inherits": "Parent A",
            "instantiation": "true",
            "setting_id": "left-child-setting",
            "speed": 200,
            "parent_only": "child-value",
            "nested": {
                "overridden": "child-value",
                "meta": { "name": "child-nested" }
            },
            "array_value": ["final"]
        }),
    );
    write_preset(
        &orca_root,
        "process/Right Child.json",
        &json!({
            "type": "process",
            "name": "Right Child",
            "from": "User",
            "inherits": "Parent B",
            "instantiation": "true",
            "setting_id": "right-child-setting",
            "speed": 200,
            "parent_only": "child-value",
            "nested": {
                "overridden": "child-value",
                "meta": { "name": "child-nested" }
            },
            "array_value": ["final"]
        }),
    );

    let raw_parent_a = fs::read_to_string(orca_root.join("process/Parent A.json"))
        .expect("read raw parent A file");
    let raw_parent_b = fs::read_to_string(orca_root.join("process/Parent B.json"))
        .expect("read raw parent B file");
    assert_ne!(
        raw_parent_a, raw_parent_b,
        "fixture regression requires differing raw parent files"
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    assert_eq!(profiles.qidi_studio_roots().len(), 1);
    assert_eq!(profiles.orca_slicer_roots().len(), 1);
    let env = synthetic_env(dir.path());

    let left = resolve_effective_preset(&profiles, &env, &process_selector("process/Left Child"))
        .expect("left child resolves through its overridden parent");
    let right = resolve_effective_preset(&profiles, &env, &process_selector("process/Right Child"))
        .expect("right child resolves through its overridden parent");

    assert_eq!(left.summary.name, "Left Child");
    assert_eq!(right.summary.name, "Right Child");
    assert_eq!(
        left.values, right.values,
        "different raw parent files must resolve to equal effective values"
    );
    assert_eq!(
        left.values,
        json!({
            "speed": 200,
            "parent_only": "child-value",
            "nested": {
                "kept": "shared-value",
                "overridden": "child-value",
                "meta": { "name": "child-nested" }
            },
            "array_value": ["final"]
        })
    );
    assert!(
        diff_values(&left.values, &right.values).is_empty(),
        "presets with differing raw parents but equal effective values yield zero differences"
    );
}

fn preset_failure_message(
    result: Result<qidi_mcp::profiles::EffectivePreset, Error>,
    case: &str,
) -> String {
    match result {
        Ok(_) => panic!("{case} must fail without a partial effective preset"),
        Err(error) => {
            assert!(
                matches!(&error, Error::Preset { .. }),
                "{case} must report a structured preset failure, got: {:?}",
                error
            );
            assert_eq!(error.kind(), "preset", "{case} failure kind");
            error.message().to_string()
        }
    }
}

#[test]
fn synthetic_config_cross_kind_parent_fails_as_missing_parent() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_preset(
        &orca_root,
        "machine/Machine Only Parent.json",
        &json!({
            "type": "machine",
            "name": "Machine Only Parent",
            "from": "User",
            "instantiation": "true",
            "nozzle_temperature": 210
        }),
    );
    write_preset(
        &orca_root,
        "process/Cross Kind Child.json",
        &json!({
            "type": "process",
            "name": "Cross Kind Child",
            "from": "User",
            "inherits": "Machine Only Parent",
            "speed": 120
        }),
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    let env = synthetic_env(dir.path());

    let parent = resolve_effective_preset(
        &profiles,
        &env,
        &ProfileSelector {
            slicer: Slicer::OrcaSlicer,
            kind: PresetKind::Machine,
            origin: Some(PresetOrigin::User),
            id: "machine/Machine Only Parent".to_string(),
        },
    )
    .expect("the parent name exists and resolves in its own kind");
    assert_eq!(parent.values, json!({ "nozzle_temperature": 210 }));

    let message = preset_failure_message(
        resolve_effective_preset(
            &profiles,
            &env,
            &process_selector("process/Cross Kind Child"),
        ),
        "cross-kind parent reference",
    );
    assert_eq!(
        message,
        "preset inherits from missing parent: Machine Only Parent"
    );
    assert!(!message.contains(&dir.path().display().to_string()));
}

#[test]
fn synthetic_config_missing_parent_fails_without_partial_result() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_preset(
        &orca_root,
        "process/Missing Parent Child.json",
        &json!({
            "type": "process",
            "name": "Missing Parent Child",
            "from": "User",
            "inherits": "Absent Parent",
            "speed": 150,
            "partial_candidate": true
        }),
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    let env = synthetic_env(dir.path());

    let message = preset_failure_message(
        resolve_effective_preset(
            &profiles,
            &env,
            &process_selector("process/Missing Parent Child"),
        ),
        "missing parent",
    );
    assert_eq!(
        message,
        "preset inherits from missing parent: Absent Parent"
    );
    assert!(!message.contains(&dir.path().display().to_string()));
}

#[test]
fn synthetic_config_cycles_fail_without_partial_result() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_preset(
        &orca_root,
        "process/Self Cycle.json",
        &json!({
            "type": "process",
            "name": "Self Cycle",
            "from": "User",
            "inherits": "Self Cycle",
            "speed": 100
        }),
    );
    write_preset(
        &orca_root,
        "process/Cycle A.json",
        &json!({
            "type": "process",
            "name": "Cycle A",
            "from": "User",
            "inherits": "Cycle B",
            "speed": 110
        }),
    );
    write_preset(
        &orca_root,
        "process/Cycle B.json",
        &json!({
            "type": "process",
            "name": "Cycle B",
            "from": "User",
            "inherits": "Cycle A",
            "speed": 120
        }),
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    let env = synthetic_env(dir.path());

    for id in ["process/Self Cycle", "process/Cycle A", "process/Cycle B"] {
        let message = preset_failure_message(
            resolve_effective_preset(&profiles, &env, &process_selector(id)),
            id,
        );
        assert_eq!(message, "preset has a cyclic inheritance chain", "{id}");
        assert!(!message.contains(&dir.path().display().to_string()));
    }
}

#[test]
fn synthetic_config_ambiguous_parent_fails_without_partial_result() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_primary = dir.path().join("orca-user-primary");
    let orca_secondary = dir.path().join("orca-user-secondary");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_preset(
        &orca_primary,
        "process/Parent One.json",
        &json!({
            "type": "process",
            "name": "Shared Parent",
            "from": "User",
            "instantiation": "false",
            "speed": 10
        }),
    );
    write_preset(
        &orca_secondary,
        "process/Parent Two.json",
        &json!({
            "type": "process",
            "name": "Shared Parent",
            "from": "User",
            "instantiation": "false",
            "speed": 20
        }),
    );
    write_preset(
        &orca_primary,
        "process/Ambiguous Child.json",
        &json!({
            "type": "process",
            "name": "Ambiguous Child",
            "from": "User",
            "inherits": "Shared Parent",
            "speed": 100
        }),
    );

    let profiles = synthetic_profile_config(
        dir.path(),
        &[qidi_root.as_path()],
        &[orca_primary.as_path(), orca_secondary.as_path()],
    );
    assert_eq!(profiles.qidi_studio_roots().len(), 1);
    assert_eq!(profiles.orca_slicer_roots().len(), 2);
    let env = synthetic_env(dir.path());

    let message = preset_failure_message(
        resolve_effective_preset(
            &profiles,
            &env,
            &process_selector("process/Ambiguous Child"),
        ),
        "ambiguous parent",
    );
    assert_eq!(
        message,
        "preset inherits from ambiguous parent: Shared Parent"
    );
    assert!(!message.contains(&dir.path().display().to_string()));
}

#[test]
fn synthetic_config_malformed_json_fails_without_partial_result() {
    let dir = TempDir::new();
    let qidi_root = dir.path().join("qidi-user");
    let orca_root = dir.path().join("orca-user");
    fs::create_dir_all(&qidi_root).expect("create synthetic qidi root");
    write_raw(
        &orca_root,
        "process/Malformed Selected.json",
        "{ not valid json SECRET_RAW_MARKER",
    );
    write_raw(
        &orca_root,
        "process/Broken Parent.json",
        "{ not valid json SECRET_RAW_MARKER",
    );
    write_preset(
        &orca_root,
        "process/Broken Child.json",
        &json!({
            "type": "process",
            "name": "Broken Child",
            "from": "User",
            "inherits": "Broken Parent",
            "speed": 100
        }),
    );

    let profiles =
        synthetic_profile_config(dir.path(), &[qidi_root.as_path()], &[orca_root.as_path()]);
    let env = synthetic_env(dir.path());
    let temp_root = dir.path().display().to_string();

    let selected_message = preset_failure_message(
        resolve_effective_preset(
            &profiles,
            &env,
            &process_selector("process/Malformed Selected"),
        ),
        "malformed selected preset",
    );
    assert_eq!(selected_message, "unknown profile selection");
    assert!(!selected_message.contains(&temp_root));
    assert!(!selected_message.contains("SECRET_RAW_MARKER"));
    assert!(!selected_message.contains("not valid json"));

    let child_message = preset_failure_message(
        resolve_effective_preset(&profiles, &env, &process_selector("process/Broken Child")),
        "malformed parent",
    );
    assert_eq!(
        child_message,
        "preset inherits from missing parent: Broken Parent"
    );
    assert!(!child_message.contains(&temp_root));
    assert!(!child_message.contains("SECRET_RAW_MARKER"));
    assert!(!child_message.contains("not valid json"));
}
