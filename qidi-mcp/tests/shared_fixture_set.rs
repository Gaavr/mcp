//! Shared synthetic fixture set checks for offline profile comparison.
//!
//! The checked-in fixture directory is test data only: it is never configured
//! as a profile root. Each test copies the fixture roots unchanged into its
//! own temporary directory and copies the checked-in configuration template
//! separately, rewriting only its four root marker paths to point at those
//! temporary roots.

mod support;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use qidi_mcp::comparison::{LocalComparisonService, ProfileComparison};
use qidi_mcp::config::ConfigFile;
use qidi_mcp::model::{
    ComparisonRequest, ComparisonResult, DifferenceState, Error, PresetKind, PresetOrigin,
    ProfileSelector, Slicer,
};
use qidi_mcp::profiles::list_profiles;
use qidi_mcp::roots::{Platform, RootEnvironment};
use serde_json::json;
use support::TempDir;

const CASE_NAME: &str = "Injected sentinel values in shared synthetic fixture roots";

const SENTINEL_TOKENS: [&str; 3] = [
    "SENTINEL_",
    "sentinel-config-printer",
    "/qidi-sentinel-absolute-root",
];

const ROOT_NAMES: [&str; 4] = ["qidi-bundled", "qidi-user", "orca-bundled", "orca-user"];

const ROOT_MARKERS: [(&str, &str); 4] = [
    (
        "/qidi-sentinel-absolute-root/template/qidi-bundled",
        "qidi-bundled",
    ),
    (
        "/qidi-sentinel-absolute-root/template/qidi-user",
        "qidi-user",
    ),
    (
        "/qidi-sentinel-absolute-root/template/orca-bundled",
        "orca-bundled",
    ),
    (
        "/qidi-sentinel-absolute-root/template/orca-user",
        "orca-user",
    ),
];

#[derive(Debug, PartialEq, Eq)]
enum SnapshotEntry {
    Directory,
    File(Vec<u8>),
    Symlink(PathBuf),
}

fn checked_in_fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("offline-profile-comparison")
}

fn collect_snapshot(root: &Path, directory: &Path, entries: &mut Vec<(PathBuf, SnapshotEntry)>) {
    let mut children: Vec<_> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read fixture directory {}: {error}", directory.display()))
        .map(|entry| entry.expect("read fixture entry"))
        .collect();
    children.sort_by_key(|entry| entry.file_name());

    for child in children {
        let path = child.path();
        let relative = path
            .strip_prefix(root)
            .expect("fixture entry must be under the snapshot root")
            .to_path_buf();
        let metadata = fs::symlink_metadata(&path)
            .unwrap_or_else(|error| panic!("read fixture metadata {}: {error}", path.display()));
        let file_type = metadata.file_type();
        if file_type.is_dir() {
            entries.push((relative, SnapshotEntry::Directory));
            collect_snapshot(root, &path, entries);
        } else if file_type.is_file() {
            let bytes = fs::read(&path)
                .unwrap_or_else(|error| panic!("read fixture file {}: {error}", path.display()));
            entries.push((relative, SnapshotEntry::File(bytes)));
        } else if file_type.is_symlink() {
            let target = fs::read_link(&path)
                .unwrap_or_else(|error| panic!("read fixture symlink {}: {error}", path.display()));
            entries.push((relative, SnapshotEntry::Symlink(target)));
        } else {
            panic!("unsupported fixture entry type at {}", path.display());
        }
    }
}

fn snapshot_tree(root: &Path) -> Vec<(PathBuf, SnapshotEntry)> {
    let mut entries = Vec::new();
    collect_snapshot(root, root, &mut entries);
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination)
        .unwrap_or_else(|error| panic!("create fixture copy {}: {error}", destination.display()));
    let mut children: Vec<_> = fs::read_dir(source)
        .unwrap_or_else(|error| panic!("read fixture source {}: {error}", source.display()))
        .map(|entry| entry.expect("read fixture source entry"))
        .collect();
    children.sort_by_key(|entry| entry.file_name());

    for child in children {
        let path = child.path();
        let target = destination.join(child.file_name());
        let metadata = fs::symlink_metadata(&path).unwrap_or_else(|error| {
            panic!("read fixture source metadata {}: {error}", path.display())
        });
        let file_type = metadata.file_type();
        if file_type.is_dir() {
            copy_tree(&path, &target);
        } else if file_type.is_file() {
            fs::copy(&path, &target).unwrap_or_else(|error| {
                panic!(
                    "copy fixture file {} to {}: {error}",
                    path.display(),
                    target.display()
                )
            });
        } else if file_type.is_symlink() {
            let link_target = fs::read_link(&path)
                .unwrap_or_else(|error| panic!("read fixture symlink {}: {error}", path.display()));
            symlink(link_target, &target).unwrap_or_else(|error| {
                panic!("create fixture symlink {}: {error}", target.display())
            });
        } else {
            panic!("unsupported fixture entry type at {}", path.display());
        }
    }
}

struct SharedFixtureCopy {
    temp: TempDir,
    fixture_root: PathBuf,
    qidi_bundled: PathBuf,
    qidi_user: PathBuf,
    orca_bundled: PathBuf,
    orca_user: PathBuf,
    config_path: PathBuf,
}

impl SharedFixtureCopy {
    fn new(label: &str) -> Self {
        let checked_in = checked_in_fixture_dir();
        assert!(
            checked_in.is_absolute() && checked_in.is_dir(),
            "checked-in fixture directory must exist: {}",
            checked_in.display()
        );

        let temp = TempDir::new("shared-fixture-set", label);
        let fixture_root = temp.path().join("fixture-copy");
        fs::create_dir_all(&fixture_root).expect("create temporary fixture copy root");

        for root_name in ROOT_NAMES {
            let source = checked_in.join(root_name);
            let destination = fixture_root.join(root_name);
            copy_tree(&source, &destination);
            assert_eq!(
                snapshot_tree(&destination),
                snapshot_tree(&source),
                "temporary fixture copy for {root_name} must match the checked-in set"
            );
        }

        let qidi_bundled = fixture_root.join("qidi-bundled");
        let qidi_user = fixture_root.join("qidi-user");
        let orca_bundled = fixture_root.join("orca-bundled");
        let orca_user = fixture_root.join("orca-user");

        let template = fs::read_to_string(checked_in.join("config.toml.template"))
            .expect("read checked-in configuration template");
        let mut rewritten = template.clone();
        for (marker, root_name) in ROOT_MARKERS {
            assert_eq!(
                rewritten.matches(marker).count(),
                1,
                "configuration template must contain root marker {marker:?} exactly once"
            );
            let replacement = fixture_root.join(root_name).display().to_string();
            rewritten = rewritten.replace(marker, &replacement);
        }
        for (marker, _) in ROOT_MARKERS {
            assert!(
                !rewritten.contains(marker),
                "rewritten configuration must replace root marker {marker:?}"
            );
        }

        let config_dir = temp.path().join("config");
        fs::create_dir_all(&config_dir).expect("create temporary configuration directory");
        let config_path = config_dir.join("config.toml");
        fs::write(&config_path, rewritten).expect("write temporary configuration");

        let copy = Self {
            temp,
            fixture_root,
            qidi_bundled,
            qidi_user,
            orca_bundled,
            orca_user,
            config_path,
        };
        copy.assert_explicit_temporary_roots(&checked_in);
        copy
    }

    fn temp_root(&self) -> &Path {
        self.temp.path()
    }

    fn assert_explicit_temporary_roots(&self, checked_in: &Path) {
        let config = ConfigFile::new(self.config_path.clone());
        let profiles = config
            .profiles()
            .expect("rewritten synthetic configuration must be valid");
        assert!(!profiles.qidi_studio_roots().is_empty());
        assert!(!profiles.orca_slicer_roots().is_empty());
        assert_eq!(
            profiles.qidi_studio_roots(),
            &[self.qidi_bundled.clone(), self.qidi_user.clone()]
        );
        assert_eq!(
            profiles.orca_slicer_roots(),
            &[self.orca_bundled.clone(), self.orca_user.clone()]
        );
        for root in profiles
            .qidi_studio_roots()
            .iter()
            .chain(profiles.orca_slicer_roots().iter())
        {
            assert!(root.is_absolute(), "root must be absolute");
            assert!(root.is_dir(), "root must exist: {}", root.display());
            assert!(
                root.starts_with(self.fixture_root.as_path()),
                "root must point at the temporary fixture copy: {}",
                root.display()
            );
            assert!(
                !root.starts_with(checked_in),
                "root must never point at the checked-in fixture set: {}",
                root.display()
            );
            assert!(
                root.starts_with(self.temp_root()),
                "root must stay inside the test-owned temporary directory: {}",
                root.display()
            );
        }

        let printer = config
            .printer()
            .expect("configuration template printer section must parse");
        assert_eq!(
            printer.base_url(),
            "http://sentinel-config-printer.invalid:7125"
        );
        assert_eq!(printer.api_key(), Some("SENTINEL_CONFIG_API_KEY_SECRET"));
    }

    fn profiles(&self) -> qidi_mcp::config::ProfileConfig {
        ConfigFile::new(self.config_path.clone())
            .profiles()
            .expect("valid synthetic profile configuration")
    }

    fn service(&self) -> LocalComparisonService {
        LocalComparisonService::from_config_path(self.config_path.clone())
    }

    fn synthetic_environment(&self) -> RootEnvironment {
        let home = self.temp_root().join("synthetic-home");
        let xdg = self.temp_root().join("synthetic-xdg");
        fs::create_dir_all(&home).expect("create synthetic home");
        fs::create_dir_all(&xdg).expect("create synthetic xdg config home");
        RootEnvironment {
            platform: Platform::Linux,
            home,
            xdg_config_home: Some(xdg),
            applications_dir: self.temp_root().join("synthetic-applications"),
            system_data_dirs: vec![self.temp_root().join("synthetic-share")],
        }
    }
}

fn assert_no_sentinels(text: &str, context: &str) {
    for token in SENTINEL_TOKENS {
        assert!(
            !text.contains(token),
            "{CASE_NAME}: {context} leaked sentinel token {token:?}: {text}"
        );
    }
}

fn assert_result_clean(result: &ComparisonResult, context: &str) {
    let serialized = serde_json::to_string(result).expect("serialize comparison result");
    assert_no_sentinels(&serialized, context);
    assert_no_sentinels(&format!("{result:?}"), context);
}

fn assert_error_clean(error: &Error, context: &str) {
    let serialized = serde_json::to_string(error).expect("serialize comparison error");
    assert_no_sentinels(&serialized, context);
    assert_no_sentinels(error.message(), context);
    assert_no_sentinels(&format!("{error:?}"), context);
}

fn selector(slicer: Slicer, origin: Option<PresetOrigin>, id: &str) -> ProfileSelector {
    ProfileSelector {
        slicer,
        kind: PresetKind::Process,
        origin,
        id: id.to_string(),
    }
}

fn request(left: ProfileSelector, right: ProfileSelector) -> ComparisonRequest {
    ComparisonRequest { left, right }
}

fn difference_paths(result: &ComparisonResult) -> Vec<Vec<&str>> {
    result
        .differences
        .iter()
        .map(|difference| difference.path.iter().map(String::as_str).collect())
        .collect()
}

fn compare_ok(
    service: &LocalComparisonService,
    request: &ComparisonRequest,
    context: &str,
) -> ComparisonResult {
    let result = service
        .compare(request)
        .unwrap_or_else(|error| panic!("{CASE_NAME}: {context} failed: {error}"));
    assert_result_clean(&result, context);
    assert!(
        result.diagnostics.is_empty(),
        "{CASE_NAME}: {context} must not produce comparison diagnostics"
    );
    result
}

fn compare_err(
    service: &LocalComparisonService,
    request: &ComparisonRequest,
    context: &str,
) -> Error {
    let error = service
        .compare(request)
        .expect_err("expected comparison failure");
    assert_error_clean(&error, context);
    error
}

#[test]
fn injected_sentinel_values_in_shared_synthetic_fixture_roots() {
    let checked_in = checked_in_fixture_dir();
    let checked_in_before = snapshot_tree(&checked_in);
    assert!(
        checked_in_before
            .iter()
            .any(|(_, entry)| matches!(entry, SnapshotEntry::Symlink(_))),
        "fixture set must contain symlink targets"
    );

    let fixture = SharedFixtureCopy::new("sentinel");
    assert_ne!(
        fixture.fixture_root.as_path(),
        checked_in.as_path(),
        "temporary fixture copy must differ from the checked-in set"
    );

    let checked_in_config_template = fs::read_to_string(checked_in.join("config.toml.template"))
        .expect("read checked-in configuration template");
    assert!(checked_in_config_template.contains("SENTINEL_CONFIG_API_KEY_SECRET"));
    assert!(checked_in_config_template.contains("/qidi-sentinel-absolute-root"));
    let template_snapshot = snapshot_tree(&checked_in);
    let all_checked_in_text = template_snapshot
        .iter()
        .filter_map(|(path, entry)| match entry {
            SnapshotEntry::File(bytes) => Some((
                path.clone(),
                String::from_utf8(bytes.clone()).expect("fixture text is UTF-8"),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    let all_text_joined = all_checked_in_text
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for token in SENTINEL_TOKENS {
        assert!(
            all_text_joined.contains(token),
            "checked-in fixture set must contain sentinel token {token:?}"
        );
    }
    let symlink_targets = template_snapshot
        .iter()
        .filter_map(|(_, entry)| match entry {
            SnapshotEntry::Symlink(target) => Some(target.display().to_string()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        symlink_targets
            .iter()
            .all(|target| target.contains("/qidi-sentinel-absolute-root")),
        "symlink targets must contain only sentinel paths"
    );

    let service = fixture.service();

    let listing = list_profiles(&fixture.profiles(), &fixture.synthetic_environment());
    let listing_json = serde_json::to_string(&listing).expect("serialize profile listing");
    assert_no_sentinels(&listing_json, "profile listing result and diagnostics");

    let differences_qidi = compare_ok(
        &service,
        &request(
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/differences-qidi-left",
            ),
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/differences-qidi-right",
            ),
        ),
        "differences-qidi",
    );
    assert_eq!(differences_qidi.summary.difference_count, 4);
    assert_eq!(
        difference_paths(&differences_qidi),
        vec![
            vec!["brim_width"],
            vec!["features"],
            vec!["infill", "pattern"],
            vec!["layer_height"],
        ]
    );
    assert_eq!(
        differences_qidi.differences[0].left.state,
        DifferenceState::Missing
    );
    assert_eq!(
        differences_qidi.differences[0].right.state,
        DifferenceState::Null
    );
    assert_eq!(
        differences_qidi.differences[1].left.value,
        json!(["a", "b"])
    );
    assert_eq!(
        differences_qidi.differences[1].right.value,
        json!(["b", "a"])
    );
    assert_eq!(differences_qidi.differences[2].left.value, json!("grid"));
    assert_eq!(differences_qidi.differences[2].right.value, json!("lines"));
    assert_eq!(differences_qidi.differences[3].left.value, json!(0.2));
    assert_eq!(differences_qidi.differences[3].right.value, json!(0.28));

    let differences_orca = compare_ok(
        &service,
        &request(
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/differences-orca-left",
            ),
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/differences-orca-right",
            ),
        ),
        "differences-orca",
    );
    assert_eq!(differences_orca.summary.difference_count, 4);
    assert_eq!(
        difference_paths(&differences_orca),
        vec![
            vec!["extra"],
            vec!["gcode", "flavor"],
            vec!["speed"],
            vec!["tags"],
        ]
    );
    assert_eq!(
        differences_orca.differences[0].left.state,
        DifferenceState::Missing
    );
    assert_eq!(
        differences_orca.differences[0].right.value,
        json!("orca-right")
    );
    assert_eq!(differences_orca.differences[1].left.value, json!("marlin"));
    assert_eq!(
        differences_orca.differences[1].right.value,
        json!("klipper")
    );
    assert_eq!(differences_orca.differences[2].left.value, json!(100));
    assert_eq!(differences_orca.differences[2].right.value, json!(180));
    assert_eq!(
        differences_orca.differences[3].left.value,
        json!(["x", "y"])
    );
    assert_eq!(
        differences_orca.differences[3].right.value,
        json!(["y", "x"])
    );

    let differences_cross = compare_ok(
        &service,
        &request(
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/differences-cross-slicer-qidi",
            ),
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/differences-cross-slicer-orca",
            ),
        ),
        "differences-cross-slicer",
    );
    assert_eq!(differences_cross.left.slicer, Slicer::QidiStudio);
    assert_eq!(differences_cross.right.slicer, Slicer::OrcaSlicer);
    assert_eq!(differences_cross.summary.difference_count, 5);
    assert_eq!(
        difference_paths(&differences_cross),
        vec![
            vec!["layer_height"],
            vec!["orca_only"],
            vec!["qidi_only"],
            vec!["shared_object", "left_specific"],
            vec!["shared_object", "right_specific"],
        ]
    );
    assert_eq!(differences_cross.differences[0].left.value, json!(0.2));
    assert_eq!(differences_cross.differences[0].right.value, json!(0.24));
    assert_eq!(
        differences_cross.differences[1].left.state,
        DifferenceState::Missing
    );
    assert_eq!(differences_cross.differences[1].right.value, json!(true));
    assert_eq!(differences_cross.differences[2].left.value, json!(true));
    assert_eq!(
        differences_cross.differences[2].right.state,
        DifferenceState::Missing
    );
    assert_eq!(differences_cross.differences[3].left.value, json!("qidi"));
    assert_eq!(differences_cross.differences[4].right.value, json!("orca"));

    let identical_qidi = compare_ok(
        &service,
        &request(
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/identical-effective-qidi-left",
            ),
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/identical-effective-qidi-right",
            ),
        ),
        "identical-effective-qidi",
    );
    assert_eq!(identical_qidi.summary.difference_count, 0);
    assert!(identical_qidi.differences.is_empty());
    assert_eq!(identical_qidi.left.name, "Identical Effective QIDI Left");
    assert_eq!(identical_qidi.right.name, "Identical Effective QIDI Right");
    let qidi_base_a = fs::read_to_string(
        fixture
            .qidi_user
            .join("process/identical-effective-qidi-base-a.json"),
    )
    .expect("read QIDI base A");
    let qidi_base_b = fs::read_to_string(
        fixture
            .qidi_user
            .join("process/identical-effective-qidi-base-b.json"),
    )
    .expect("read QIDI base B");
    assert_ne!(
        qidi_base_a, qidi_base_b,
        "identical-effective-qidi raw parent files must differ"
    );

    let identical_orca = compare_ok(
        &service,
        &request(
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/identical-effective-orca-left",
            ),
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/identical-effective-orca-right",
            ),
        ),
        "identical-effective-orca",
    );
    assert_eq!(identical_orca.summary.difference_count, 0);
    assert!(identical_orca.differences.is_empty());
    assert_eq!(identical_orca.left.name, "Identical Effective Orca Left");
    assert_eq!(identical_orca.right.name, "Identical Effective Orca Right");
    let orca_base_a = fs::read_to_string(
        fixture
            .orca_user
            .join("process/identical-effective-orca-base-a.json"),
    )
    .expect("read Orca base A");
    let orca_base_b = fs::read_to_string(
        fixture
            .orca_user
            .join("process/identical-effective-orca-base-b.json"),
    )
    .expect("read Orca base B");
    assert_ne!(
        orca_base_a, orca_base_b,
        "identical-effective-orca raw parent files must differ"
    );

    let broken_qidi = compare_err(
        &service,
        &request(
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/broken-chain-qidi",
            ),
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/differences-qidi-right",
            ),
        ),
        "broken-chain-qidi",
    );
    assert!(matches!(&broken_qidi, Error::Preset { .. }));
    assert!(
        broken_qidi
            .message()
            .contains("left preset [qidi_studio process process/broken-chain-qidi]")
    );
    assert!(broken_qidi.message().contains("missing parent"));

    let broken_orca = compare_err(
        &service,
        &request(
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/broken-chain-orca",
            ),
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/differences-orca-right",
            ),
        ),
        "broken-chain-orca",
    );
    assert!(matches!(&broken_orca, Error::Preset { .. }));
    assert!(
        broken_orca
            .message()
            .contains("left preset [orca_slicer process process/broken-chain-orca]")
    );
    assert!(broken_orca.message().contains("missing parent"));

    let ambiguous_qidi = compare_err(
        &service,
        &request(
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::Bundled),
                "QIDIStudio/process/ambiguous-duplicate-id-qidi",
            ),
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::User),
                "process/differences-qidi-right",
            ),
        ),
        "ambiguous-duplicate-id-qidi",
    );
    assert!(matches!(&ambiguous_qidi, Error::Preset { .. }));
    assert!(
        ambiguous_qidi
            .message()
            .contains("ambiguous profile selection: 2 matching candidates")
    );

    let ambiguous_orca = compare_err(
        &service,
        &request(
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::Bundled),
                "OrcaSlicer/process/ambiguous-duplicate-id-orca",
            ),
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/differences-orca-right",
            ),
        ),
        "ambiguous-duplicate-id-orca",
    );
    assert!(matches!(&ambiguous_orca, Error::Preset { .. }));
    assert!(
        ambiguous_orca
            .message()
            .contains("ambiguous profile selection: 2 matching candidates")
    );

    let same_name = compare_ok(
        &service,
        &request(
            selector(
                Slicer::QidiStudio,
                Some(PresetOrigin::Bundled),
                "QIDIStudio/process/cross-slicer-same-name-process-qidi",
            ),
            selector(
                Slicer::OrcaSlicer,
                Some(PresetOrigin::User),
                "process/cross-slicer-same-name-process-orca",
            ),
        ),
        "cross-slicer-same-name-process",
    );
    assert_eq!(same_name.left.slicer, Slicer::QidiStudio);
    assert_eq!(same_name.left.origin, PresetOrigin::Bundled);
    assert_eq!(same_name.left.name, "Cross Slicer Same Name Process");
    assert_eq!(same_name.right.slicer, Slicer::OrcaSlicer);
    assert_eq!(same_name.right.origin, PresetOrigin::User);
    assert_eq!(same_name.right.name, "Cross Slicer Same Name Process");
    assert_ne!(same_name.left.id, same_name.right.id);
    assert_ne!(same_name.left.slicer, same_name.right.slicer);
    assert_ne!(same_name.left.origin, same_name.right.origin);
    assert_eq!(same_name.summary.difference_count, 2);
    assert_eq!(
        difference_paths(&same_name),
        vec![vec!["origin_probe"], vec!["speed"]]
    );

    let checked_in_after = snapshot_tree(&checked_in);
    assert_eq!(
        checked_in_before, checked_in_after,
        "{CASE_NAME}: the checked-in fixture set must remain unchanged"
    );
}
