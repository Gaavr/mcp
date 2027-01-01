mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qidi_mcp::config::{ConfigFile, ProfileConfig};
use qidi_mcp::model::{Error, PresetKind, PresetOrigin, PresetSummary, ProfileSelector, Slicer};
use qidi_mcp::profiles::{list_profiles_from_roots, resolve_profile, resolve_profile_from_roots};
use qidi_mcp::roots::{Platform, ProfileRoot, RootEnvironment};
use serde_json::{Value, json};
use support::TempConfig;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "qidi-mcp-selection-test-{}-{id}",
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

fn touch_dir(path: &Path) {
    fs::create_dir_all(path).expect("create fixture root");
}

fn toml_paths(paths: &[&Path]) -> String {
    paths
        .iter()
        .map(|path| format!("\"{}\"", path.display()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn profile_config(qidi: &[&Path], orca: &[&Path]) -> ProfileConfig {
    assert!(
        !qidi.is_empty() && !orca.is_empty(),
        "synthetic configuration requires non-empty explicit roots for both slicers"
    );
    for path in qidi.iter().chain(orca.iter()) {
        assert!(
            path.is_dir(),
            "configured root must exist: {}",
            path.display()
        );
    }
    let contents = format!(
        "[profiles]\nqidi_studio_roots = [{}]\norca_slicer_roots = [{}]\n",
        toml_paths(qidi),
        toml_paths(orca)
    );
    let config = TempConfig::new(&contents);
    ConfigFile::new(config.path())
        .profiles()
        .expect("valid synthetic profile configuration")
}

fn synthetic_env(dir: &Path) -> RootEnvironment {
    let home = dir.join("synthetic-home");
    touch_dir(&home);
    let xdg = dir.join("synthetic-xdg");
    touch_dir(&xdg);
    RootEnvironment {
        platform: Platform::Linux,
        home,
        xdg_config_home: Some(xdg),
        applications_dir: dir.join("synthetic-applications"),
        system_data_dirs: Vec::new(),
    }
}

fn resolve_via_config(
    dir: &Path,
    qidi_roots: &[&Path],
    orca_roots: &[&Path],
    selector: &ProfileSelector,
) -> Result<PresetSummary, Error> {
    let profiles = profile_config(qidi_roots, orca_roots);
    let env = synthetic_env(dir);
    resolve_profile(&profiles, &env, selector)
}

fn write_bundled_processes(root: &Path, vendor: &str, presets: &[(&str, &str)]) {
    let list: Vec<Value> = presets
        .iter()
        .map(|(sub_path, name)| json!({ "name": name, "sub_path": sub_path }))
        .collect();
    write_json(
        &root.join(format!("{vendor}.json")),
        &json!({ "name": vendor, "process_list": list }),
    );
    for (sub_path, name) in presets {
        write_preset(
            root,
            &format!("{vendor}/{sub_path}"),
            json!({
                "type": "process",
                "name": name,
                "instantiation": "true"
            }),
        );
    }
}

fn selector(
    slicer: Slicer,
    kind: PresetKind,
    origin: Option<PresetOrigin>,
    id: &str,
) -> ProfileSelector {
    ProfileSelector {
        slicer,
        kind,
        origin,
        id: id.to_string(),
    }
}

fn assert_ambiguous(result: Result<PresetSummary, Error>) {
    let error = result.expect_err("ambiguous selection must fail");
    assert!(
        matches!(&error, Error::Preset { .. }),
        "expected preset error, got {error:?}"
    );
    assert!(
        error.message().contains("ambiguous profile selection"),
        "unexpected error message: {}",
        error.message()
    );
}

fn assert_unknown(result: Result<PresetSummary, Error>) {
    let error = result.expect_err("unknown selection must fail");
    assert!(
        matches!(&error, Error::Preset { .. }),
        "expected preset error, got {error:?}"
    );
    assert!(
        error.message().contains("unknown profile selection"),
        "unexpected error message: {}",
        error.message()
    );
    assert!(
        !error.message().contains("ambiguous"),
        "unknown selection must not report ambiguity: {}",
        error.message()
    );
}

fn synthetic_cross_origin_roots(dir: &Path) -> Vec<ProfileRoot> {
    let bundled = dir.join("synthetic-cross-origin/bundled");
    let user = dir.join("synthetic-cross-origin/user");
    write_bundled_processes(
        &bundled,
        "process",
        &[("Shared Process.json", "Bundled Shared Process")],
    );
    write_preset(
        &user,
        "process/Shared Process.json",
        json!({
            "type": "process",
            "name": "User Shared Process",
            "instantiation": "true"
        }),
    );
    vec![
        ProfileRoot {
            slicer: Slicer::OrcaSlicer,
            origin: PresetOrigin::Bundled,
            path: bundled,
        },
        ProfileRoot {
            slicer: Slicer::OrcaSlicer,
            origin: PresetOrigin::User,
            path: user,
        },
    ]
}

#[test]
fn duplicate_names_across_slicers_resolve_distinctly() {
    let dir = TempDir::new();
    let qidi_bundled = dir.path().join("qidi-bundled");
    let orca_user = dir.path().join("orca-user");
    write_bundled_processes(
        &qidi_bundled,
        "Vendor",
        &[("process/Shared Process.json", "Shared Process")],
    );
    write_preset(
        &orca_user,
        "process/Shared Process.json",
        json!({
            "type": "process",
            "name": "Shared Process",
            "instantiation": "true"
        }),
    );

    let qidi = resolve_via_config(
        dir.path(),
        &[&qidi_bundled],
        &[&orca_user],
        &selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            None,
            "Vendor/process/Shared Process",
        ),
    )
    .expect("QIDI Studio preset resolves");
    let orca = resolve_via_config(
        dir.path(),
        &[&qidi_bundled],
        &[&orca_user],
        &selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            None,
            "process/Shared Process",
        ),
    )
    .expect("OrcaSlicer preset resolves");

    assert_eq!(qidi.name, "Shared Process");
    assert_eq!(orca.name, "Shared Process");
    assert_eq!(qidi.slicer, Slicer::QidiStudio);
    assert_eq!(orca.slicer, Slicer::OrcaSlicer);
    assert_eq!(qidi.origin, PresetOrigin::Bundled);
    assert_eq!(orca.origin, PresetOrigin::User);
    assert_ne!(qidi.id, orca.id);
    assert_ne!(qidi, orca);
}

#[test]
fn explicit_origin_disambiguates_identical_identity_across_synthetic_roots() {
    let dir = TempDir::new();
    let roots = synthetic_cross_origin_roots(dir.path());

    let listed = list_profiles_from_roots(&roots);
    let matching: Vec<&PresetSummary> = listed
        .presets
        .iter()
        .filter(|preset| preset.id == "process/Shared Process")
        .collect();
    assert_eq!(matching.len(), 2);
    assert_eq!(matching[0].origin, PresetOrigin::Bundled);
    assert_eq!(matching[1].origin, PresetOrigin::User);

    for order in [
        roots.clone(),
        roots.iter().rev().cloned().collect::<Vec<_>>(),
    ] {
        let bundled = resolve_profile_from_roots(
            &order,
            &selector(
                Slicer::OrcaSlicer,
                PresetKind::Process,
                Some(PresetOrigin::Bundled),
                "process/Shared Process",
            ),
        )
        .expect("explicit bundled origin resolves");
        assert_eq!(bundled.origin, PresetOrigin::Bundled);
        assert_eq!(bundled.name, "Bundled Shared Process");

        let user = resolve_profile_from_roots(
            &order,
            &selector(
                Slicer::OrcaSlicer,
                PresetKind::Process,
                Some(PresetOrigin::User),
                "process/Shared Process",
            ),
        )
        .expect("explicit user origin resolves");
        assert_eq!(user.origin, PresetOrigin::User);
        assert_eq!(user.name, "User Shared Process");
    }
}

#[test]
fn selector_without_origin_is_ambiguous_across_origins_regardless_of_root_order() {
    let dir = TempDir::new();
    let roots = synthetic_cross_origin_roots(dir.path());

    for order in [
        roots.clone(),
        roots.iter().rev().cloned().collect::<Vec<_>>(),
    ] {
        assert_ambiguous(resolve_profile_from_roots(
            &order,
            &selector(
                Slicer::OrcaSlicer,
                PresetKind::Process,
                None,
                "process/Shared Process",
            ),
        ));
    }
}

#[test]
fn duplicate_identity_within_one_root_fails_as_ambiguous() {
    let dir = TempDir::new();
    let qidi_empty = dir.path().join("qidi-empty");
    let orca_bundled = dir.path().join("orca-bundled");
    touch_dir(&qidi_empty);
    write_bundled_processes(
        &orca_bundled,
        "Vendor",
        &[("process/Same.json", "Same"), ("process/Same.json", "Same")],
    );

    assert_ambiguous(resolve_via_config(
        dir.path(),
        &[&qidi_empty],
        &[&orca_bundled],
        &selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            None,
            "Vendor/process/Same",
        ),
    ));
    assert_ambiguous(resolve_via_config(
        dir.path(),
        &[&qidi_empty],
        &[&orca_bundled],
        &selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            Some(PresetOrigin::Bundled),
            "Vendor/process/Same",
        ),
    ));
}

#[test]
fn multiple_matching_roots_of_same_origin_remain_ambiguous_with_explicit_origin() {
    let dir = TempDir::new();
    let qidi_one = dir.path().join("qidi-bundled-one");
    let qidi_two = dir.path().join("qidi-bundled-two");
    let orca_one = dir.path().join("orca-user-one");
    let orca_two = dir.path().join("orca-user-two");
    for root in [&qidi_one, &qidi_two] {
        write_bundled_processes(root, "Vendor", &[("process/Same.json", "Bundled Same")]);
    }
    for root in [&orca_one, &orca_two] {
        write_preset(
            root,
            "process/Same.json",
            json!({
                "type": "process",
                "name": "User Same",
                "instantiation": "true"
            }),
        );
    }

    assert_ambiguous(resolve_via_config(
        dir.path(),
        &[&qidi_one, &qidi_two],
        &[&orca_one, &orca_two],
        &selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            Some(PresetOrigin::Bundled),
            "Vendor/process/Same",
        ),
    ));
    assert_ambiguous(resolve_via_config(
        dir.path(),
        &[&qidi_one, &qidi_two],
        &[&orca_one, &orca_two],
        &selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            Some(PresetOrigin::User),
            "process/Same",
        ),
    ));
}

#[test]
fn duplicate_identities_across_configured_roots_are_ambiguous_regardless_of_root_order() {
    let dir = TempDir::new();
    let qidi_empty = dir.path().join("qidi-empty");
    let orca_one = dir.path().join("orca-user-one");
    let orca_two = dir.path().join("orca-user-two");
    touch_dir(&qidi_empty);
    for (root, name) in [(&orca_one, "First User"), (&orca_two, "Second User")] {
        write_preset(
            root,
            "process/Duplicated.json",
            json!({
                "type": "process",
                "name": name,
                "instantiation": "true"
            }),
        );
    }

    let orders: [[&Path; 2]; 2] = [[&orca_one, &orca_two], [&orca_two, &orca_one]];
    for roots in &orders {
        assert_ambiguous(resolve_via_config(
            dir.path(),
            &[&qidi_empty],
            roots,
            &selector(
                Slicer::OrcaSlicer,
                PresetKind::Process,
                None,
                "process/Duplicated",
            ),
        ));
    }
}

#[test]
fn unknown_selectors_match_nothing() {
    let dir = TempDir::new();
    let qidi_user = dir.path().join("qidi-user");
    let orca_user = dir.path().join("orca-user");
    write_preset(
        &qidi_user,
        "process/Known.json",
        json!({
            "type": "process",
            "name": "Known",
            "instantiation": "true"
        }),
    );
    write_preset(
        &orca_user,
        "filament/Known Filament.json",
        json!({
            "type": "filament",
            "name": "Known Filament",
            "instantiation": "true"
        }),
    );

    let cases = [
        selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            None,
            "process/Missing",
        ),
        selector(
            Slicer::QidiStudio,
            PresetKind::Machine,
            None,
            "process/Known",
        ),
        selector(
            Slicer::OrcaSlicer,
            PresetKind::Process,
            None,
            "process/Known",
        ),
        selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            Some(PresetOrigin::Bundled),
            "process/Known",
        ),
        selector(Slicer::QidiStudio, PresetKind::Process, None, ""),
    ];

    for case in &cases {
        assert_unknown(resolve_via_config(
            dir.path(),
            &[&qidi_user],
            &[&orca_user],
            case,
        ));
    }

    let known = resolve_via_config(
        dir.path(),
        &[&qidi_user],
        &[&orca_user],
        &selector(
            Slicer::QidiStudio,
            PresetKind::Process,
            None,
            "process/Known",
        ),
    )
    .expect("known selector resolves");
    assert_eq!(known.name, "Known");
    assert_eq!(known.origin, PresetOrigin::User);
}

#[test]
fn hidden_bases_are_rejected_as_not_selectable() {
    let dir = TempDir::new();
    let qidi_user = dir.path().join("qidi-user");
    let orca_bundled = dir.path().join("orca-bundled");
    write_preset(
        &qidi_user,
        "machine/Hidden Base.json",
        json!({
            "type": "machine",
            "name": "Hidden Base",
            "instantiation": "false"
        }),
    );
    write_json(
        &orca_bundled.join("Vendor.json"),
        &json!({
            "name": "Vendor",
            "machine_list": [
                {"name": "Hidden Machine", "sub_path": "machine/Hidden Machine.json"}
            ]
        }),
    );
    write_preset(
        &orca_bundled,
        "Vendor/machine/Hidden Machine.json",
        json!({
            "type": "machine",
            "name": "Hidden Machine",
            "instantiation": "false"
        }),
    );

    let cases = [
        selector(
            Slicer::QidiStudio,
            PresetKind::Machine,
            Some(PresetOrigin::User),
            "machine/Hidden Base",
        ),
        selector(
            Slicer::OrcaSlicer,
            PresetKind::Machine,
            Some(PresetOrigin::Bundled),
            "Vendor/machine/Hidden Machine",
        ),
    ];

    for case in &cases {
        let result = resolve_via_config(dir.path(), &[&qidi_user], &[&orca_bundled], case);
        let error = result.expect_err("hidden base must not resolve");
        assert!(matches!(&error, Error::Preset { .. }));
        assert!(
            error.message().contains("hidden base is not selectable"),
            "unexpected error message: {}",
            error.message()
        );
        assert!(
            !error.message().contains("ambiguous"),
            "hidden base must not be ambiguous: {}",
            error.message()
        );
    }
}
