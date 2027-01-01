use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qidi_mcp::model::{Error, PresetKind, PresetOrigin, ProfileSelector, Slicer};
use qidi_mcp::profiles::resolve_effective_preset_from_roots;
use qidi_mcp::roots::ProfileRoot;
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
