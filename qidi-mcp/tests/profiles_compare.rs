//! CLI and MCP integration tests for offline profile comparison.
//!
//! Every test copies the checked-in shared fixture set unchanged into its own
//! temporary directory, copies the checked-in configuration template into its
//! own temporary configuration location and rewrites only its root path
//! fields. CLI and MCP child processes run with a synthetic `HOME` and
//! `XDG_CONFIG_HOME` inside that temporary directory.

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use qidi_mcp::config::ConfigFile;
use serde_json::{Value, json};
use support::TempDir;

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

fn collect_snapshot(root: &Path, directory: &Path, entries: &mut BTreeMap<PathBuf, SnapshotEntry>) {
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
            entries.insert(relative, SnapshotEntry::Directory);
            collect_snapshot(root, &path, entries);
        } else if file_type.is_file() {
            let bytes = fs::read(&path)
                .unwrap_or_else(|error| panic!("read fixture file {}: {error}", path.display()));
            entries.insert(relative, SnapshotEntry::File(bytes));
        } else if file_type.is_symlink() {
            let target = fs::read_link(&path)
                .unwrap_or_else(|error| panic!("read fixture symlink {}: {error}", path.display()));
            entries.insert(relative, SnapshotEntry::Symlink(target));
        } else {
            panic!("unsupported fixture entry type at {}", path.display());
        }
    }
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, SnapshotEntry> {
    let mut entries = BTreeMap::new();
    collect_snapshot(root, root, &mut entries);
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
    checked_in: PathBuf,
    fixture_root: PathBuf,
    config_path: PathBuf,
    home: PathBuf,
    xdg_config_home: PathBuf,
}

impl SharedFixtureCopy {
    fn new(label: &str) -> Self {
        let checked_in = checked_in_fixture_dir();
        assert!(
            checked_in.is_absolute() && checked_in.is_dir(),
            "checked-in fixture directory must exist: {}",
            checked_in.display()
        );

        let temp = TempDir::new("profiles-compare-cli", label);
        let fixture_root = temp.path().join("fixture-copy");
        fs::create_dir_all(&fixture_root).expect("create temporary fixture copy root");

        for root_name in ROOT_NAMES {
            let source = checked_in.join(root_name);
            let destination = fixture_root.join(root_name);
            let source_snapshot = snapshot_tree(&source);
            copy_tree(&source, &destination);
            assert_eq!(
                snapshot_tree(&destination),
                source_snapshot,
                "temporary fixture copy for {root_name} must match the checked-in set unchanged"
            );
        }

        let template = fs::read_to_string(checked_in.join("config.toml.template"))
            .expect("read checked-in configuration template");
        let mut rewritten = template;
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

        let home = temp.path().join("synthetic-home");
        let xdg_config_home = temp.path().join("synthetic-xdg-config");
        fs::create_dir_all(&home).expect("create synthetic HOME");
        fs::create_dir_all(&xdg_config_home).expect("create synthetic XDG_CONFIG_HOME");
        assert!(home.starts_with(temp.path()));
        assert!(xdg_config_home.starts_with(temp.path()));

        let fixture = Self {
            temp,
            checked_in,
            fixture_root,
            config_path,
            home,
            xdg_config_home,
        };
        fixture.assert_explicit_temporary_roots();
        fixture
    }

    fn temp_root(&self) -> &Path {
        self.temp.path()
    }

    fn assert_explicit_temporary_roots(&self) {
        let profiles = ConfigFile::new(self.config_path.clone())
            .profiles()
            .expect("rewritten synthetic configuration must be valid");
        assert_eq!(
            profiles.qidi_studio_roots(),
            &[
                self.fixture_root.join("qidi-bundled"),
                self.fixture_root.join("qidi-user"),
            ]
        );
        assert_eq!(
            profiles.orca_slicer_roots(),
            &[
                self.fixture_root.join("orca-bundled"),
                self.fixture_root.join("orca-user"),
            ]
        );
        for root in profiles
            .qidi_studio_roots()
            .iter()
            .chain(profiles.orca_slicer_roots().iter())
        {
            assert!(root.is_absolute(), "root must be absolute");
            assert!(root.is_dir(), "root must exist: {}", root.display());
            assert!(
                root.starts_with(&self.fixture_root),
                "root must point at the temporary fixture copy: {}",
                root.display()
            );
            assert!(
                !root.starts_with(&self.checked_in),
                "root must never point at the checked-in fixture set: {}",
                root.display()
            );
            assert!(
                root.starts_with(self.temp_root()),
                "root must stay inside the test-owned temporary directory: {}",
                root.display()
            );
        }
    }

    fn assert_clean_output(&self, text: &str, context: &str) {
        for token in SENTINEL_TOKENS {
            assert!(
                !text.contains(token),
                "{context}: leaked sentinel token {token:?}: {text}"
            );
        }
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut forbidden_paths = vec![
            self.temp_root().display().to_string(),
            self.checked_in.display().to_string(),
            manifest_dir.display().to_string(),
        ];
        if let Ok(canonical) = self.temp_root().canonicalize() {
            forbidden_paths.push(canonical.display().to_string());
        }
        if let Ok(canonical) = self.checked_in.canonicalize() {
            forbidden_paths.push(canonical.display().to_string());
        }
        if let Ok(canonical) = manifest_dir.canonicalize() {
            forbidden_paths.push(canonical.display().to_string());
        }
        for path in forbidden_paths {
            assert!(
                !text.contains(&path),
                "{context}: leaked absolute path {path:?}: {text}"
            );
        }
    }

    fn qidic(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_qidic"));
        command
            .current_dir(self.temp_root())
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg_config_home)
            .env_remove("QIDIC_CONFIG");
        command
    }

    fn compare(
        &self,
        left: SelectorSpec,
        right: SelectorSpec,
        config_path: &Path,
        extra_args: &[&str],
    ) -> Output {
        let mut command = self.qidic();
        command.args(["profiles", "compare"]);
        push_selector(&mut command, "left", left);
        push_selector(&mut command, "right", right);
        command.arg("--config").arg(config_path);
        command.args(extra_args);
        command
            .output()
            .expect("run qidic profiles compare as a child process")
    }
}

#[derive(Clone, Copy)]
struct SelectorSpec {
    slicer: &'static str,
    kind: &'static str,
    origin: Option<&'static str>,
    id: &'static str,
}

fn push_selector(command: &mut Command, prefix: &str, selector: SelectorSpec) {
    command
        .arg(format!("--{prefix}-slicer"))
        .arg(selector.slicer)
        .arg(format!("--{prefix}-kind"))
        .arg(selector.kind);
    if let Some(origin) = selector.origin {
        command.arg(format!("--{prefix}-origin")).arg(origin);
    }
    command.arg(format!("--{prefix}-id")).arg(selector.id);
}

fn user_selector(slicer: &'static str, id: &'static str) -> SelectorSpec {
    SelectorSpec {
        slicer,
        kind: "process",
        origin: Some("user"),
        id,
    }
}

fn bundled_selector(slicer: &'static str, id: &'static str) -> SelectorSpec {
    SelectorSpec {
        slicer,
        kind: "process",
        origin: Some("bundled"),
        id,
    }
}

struct DifferencesCase {
    label: &'static str,
    left: SelectorSpec,
    right: SelectorSpec,
    expected_paths: &'static [&'static str],
    expected_text: &'static str,
}

const DIFFERENCES_CASES: [DifferencesCase; 3] = [
    DifferencesCase {
        label: "differences-qidi",
        left: SelectorSpec {
            slicer: "qidi_studio",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-qidi-left",
        },
        right: SelectorSpec {
            slicer: "qidi_studio",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-qidi-right",
        },
        expected_paths: &["brim_width", "features", "infill.pattern", "layer_height"],
        expected_text: "Left: QIDI Studio process user: Differences QIDI Left [process/differences-qidi-left]\nRight: QIDI Studio process user: Differences QIDI Right [process/differences-qidi-right]\nDifferences: 4\nbrim_width: <missing> -> null\nfeatures: [\"a\",\"b\"] -> [\"b\",\"a\"]\ninfill.pattern: \"grid\" -> \"lines\"\nlayer_height: 0.2 -> 0.28\n",
    },
    DifferencesCase {
        label: "differences-orca",
        left: SelectorSpec {
            slicer: "orca_slicer",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-orca-left",
        },
        right: SelectorSpec {
            slicer: "orca_slicer",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-orca-right",
        },
        expected_paths: &["extra", "gcode.flavor", "speed", "tags"],
        expected_text: "Left: OrcaSlicer process user: Differences Orca Left [process/differences-orca-left]\nRight: OrcaSlicer process user: Differences Orca Right [process/differences-orca-right]\nDifferences: 4\nextra: <missing> -> \"orca-right\"\ngcode.flavor: \"marlin\" -> \"klipper\"\nspeed: 100 -> 180\ntags: [\"x\",\"y\"] -> [\"y\",\"x\"]\n",
    },
    DifferencesCase {
        label: "differences-cross-slicer",
        left: SelectorSpec {
            slicer: "qidi_studio",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-cross-slicer-qidi",
        },
        right: SelectorSpec {
            slicer: "orca_slicer",
            kind: "process",
            origin: Some("user"),
            id: "process/differences-cross-slicer-orca",
        },
        expected_paths: &[
            "layer_height",
            "orca_only",
            "qidi_only",
            "shared_object.left_specific",
            "shared_object.right_specific",
        ],
        expected_text: "Left: QIDI Studio process user: Cross Slicer Differences QIDI [process/differences-cross-slicer-qidi]\nRight: OrcaSlicer process user: Cross Slicer Differences Orca [process/differences-cross-slicer-orca]\nDifferences: 5\nlayer_height: 0.2 -> 0.24\norca_only: <missing> -> true\nqidi_only: true -> <missing>\nshared_object.left_specific: \"qidi\" -> <missing>\nshared_object.right_specific: <missing> -> \"orca\"\n",
    },
];

fn assert_object_keys(value: &Value, expected: &[&str], context: &str) {
    let object = value
        .as_object()
        .unwrap_or_else(|| panic!("{context}: expected a JSON object, got {value}"));
    let actual: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    let expected: BTreeSet<&str> = expected.iter().copied().collect();
    assert_eq!(actual, expected, "{context}: unexpected JSON fields");
}

fn assert_json_contract(value: &Value) {
    assert_object_keys(
        value,
        &["left", "right", "differences", "summary", "diagnostics"],
        "comparison result",
    );

    for field in ["left", "right"] {
        let side = &value[field];
        assert_object_keys(
            side,
            &["slicer", "kind", "origin", "id", "name", "slicer_version"],
            &format!("{field} reference"),
        );
        assert_eq!(
            side["slicer_version"],
            Value::Null,
            "{field}.slicer_version must be nullable when unknown"
        );
    }

    let differences = value["differences"]
        .as_array()
        .expect("differences must be an array");
    for (index, difference) in differences.iter().enumerate() {
        let context = format!("differences[{index}]");
        assert_object_keys(difference, &["path", "left", "right"], &context);
        let path = difference["path"]
            .as_array()
            .unwrap_or_else(|| panic!("{context}.path must be an array"));
        assert!(!path.is_empty(), "{context}.path must not be empty");
        for segment in path {
            let segment = segment
                .as_str()
                .unwrap_or_else(|| panic!("{context}.path segment must be a string"));
            assert!(
                !segment.starts_with('/'),
                "{context}.path segment must be relative"
            );
        }
        for side in ["left", "right"] {
            let side_value = &difference[side];
            assert_object_keys(
                side_value,
                &["state", "value"],
                &format!("{context}.{side}"),
            );
            let state = side_value["state"]
                .as_str()
                .unwrap_or_else(|| panic!("{context}.{side}.state must be a string"));
            assert!(
                ["missing", "null", "empty_string", "empty_array", "value"].contains(&state),
                "{context}.{side}.state {state:?} is not documented"
            );
            if state != "value" {
                assert_eq!(
                    side_value["value"],
                    Value::Null,
                    "{context}.{side}.value must be null for state {state}"
                );
            }
        }
    }

    let summary = &value["summary"];
    assert_object_keys(summary, &["difference_count"], "summary");
    assert_eq!(
        summary["difference_count"].as_u64(),
        Some(differences.len() as u64),
        "summary.difference_count must match differences length"
    );

    let diagnostics = value["diagnostics"]
        .as_array()
        .expect("diagnostics must be an array");
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        assert_object_keys(
            diagnostic,
            &["slicer", "origin", "kind", "id", "message"],
            &format!("diagnostics[{index}]"),
        );
        assert!(
            diagnostic["message"].as_str().is_some(),
            "diagnostics[{index}].message must be a string"
        );
    }
}

#[test]
fn completed_differences_exit_zero_with_contract_json_and_deterministic_text() {
    let fixture = SharedFixtureCopy::new("differences");

    for case in &DIFFERENCES_CASES {
        let json_output = fixture.compare(
            case.left,
            case.right,
            &fixture.config_path,
            &["--format", "json"],
        );
        assert_eq!(
            json_output.status.code(),
            Some(0),
            "{}: completed differences must exit 0",
            case.label
        );
        assert!(
            json_output.stderr.is_empty(),
            "{}: unexpected stderr: {}",
            case.label,
            String::from_utf8_lossy(&json_output.stderr)
        );
        let json_text = String::from_utf8(json_output.stdout.clone()).expect("UTF-8 JSON output");
        fixture.assert_clean_output(&json_text, &format!("{} JSON stdout", case.label));

        let value: Value = serde_json::from_str(&json_text).expect("valid comparison JSON");
        assert_json_contract(&value);
        assert_eq!(value["left"]["slicer"], json!(case.left.slicer));
        assert_eq!(value["left"]["kind"], json!(case.left.kind));
        assert_eq!(value["left"]["origin"], json!(case.left.origin));
        assert_eq!(value["left"]["id"], json!(case.left.id));
        assert_eq!(value["right"]["slicer"], json!(case.right.slicer));
        assert_eq!(value["right"]["kind"], json!(case.right.kind));
        assert_eq!(value["right"]["origin"], json!(case.right.origin));
        assert_eq!(value["right"]["id"], json!(case.right.id));

        let difference_paths: Vec<String> = value["differences"]
            .as_array()
            .expect("differences array")
            .iter()
            .map(|difference| {
                difference["path"]
                    .as_array()
                    .expect("path array")
                    .iter()
                    .map(|segment| segment.as_str().expect("path segment"))
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .collect();
        assert_eq!(
            difference_paths,
            case.expected_paths
                .iter()
                .map(|path| path.to_string())
                .collect::<Vec<_>>(),
            "{}: unexpected difference ordering",
            case.label
        );
        assert!(
            value["diagnostics"]
                .as_array()
                .expect("diagnostics")
                .is_empty()
        );

        let json_flag_output =
            fixture.compare(case.left, case.right, &fixture.config_path, &["--json"]);
        assert_eq!(json_flag_output.status.code(), Some(0));
        assert!(json_flag_output.stderr.is_empty());
        assert_eq!(
            json_flag_output.stdout, json_output.stdout,
            "{}: --json must match --format json",
            case.label
        );

        let default_output = fixture.compare(case.left, case.right, &fixture.config_path, &[]);
        assert_eq!(
            default_output.status.code(),
            Some(0),
            "{}: default text output must exit 0",
            case.label
        );
        assert!(
            default_output.stderr.is_empty(),
            "{}: unexpected default text stderr: {}",
            case.label,
            String::from_utf8_lossy(&default_output.stderr)
        );
        let default_text =
            String::from_utf8(default_output.stdout).expect("UTF-8 default text output");
        fixture.assert_clean_output(
            &default_text,
            &format!("{} default text stdout", case.label),
        );

        let format_text_output = fixture.compare(
            case.left,
            case.right,
            &fixture.config_path,
            &["--format", "text"],
        );
        assert_eq!(
            format_text_output.status.code(),
            Some(0),
            "{}: --format text output must exit 0",
            case.label
        );
        assert!(
            format_text_output.stderr.is_empty(),
            "{}: unexpected --format text stderr: {}",
            case.label,
            String::from_utf8_lossy(&format_text_output.stderr)
        );
        let format_text =
            String::from_utf8(format_text_output.stdout).expect("UTF-8 explicit text output");
        fixture.assert_clean_output(
            &format_text,
            &format!("{} explicit text stdout", case.label),
        );

        assert_eq!(
            default_text, case.expected_text,
            "{}: default text output must list every difference in deterministic order",
            case.label
        );
        assert_eq!(
            format_text, case.expected_text,
            "{}: --format text output must list every difference in deterministic order",
            case.label
        );
        assert_eq!(
            default_text, format_text,
            "{}: default output must match --format text",
            case.label
        );
    }
}

#[test]
fn broken_inheritance_chain_exits_nonzero_without_partial_result() {
    let fixture = SharedFixtureCopy::new("broken-chain");
    let empty: &[&str] = &[];
    let text: &[&str] = &["--format", "text"];
    let json_format: &[&str] = &["--format", "json"];
    let formats = [empty, text, json_format];
    let cases = [
        (
            "broken-chain-qidi",
            SelectorSpec {
                slicer: "qidi_studio",
                kind: "process",
                origin: Some("user"),
                id: "process/broken-chain-qidi",
            },
            user_selector("qidi_studio", "process/differences-qidi-right"),
            "qidi_studio",
        ),
        (
            "broken-chain-orca",
            SelectorSpec {
                slicer: "orca_slicer",
                kind: "process",
                origin: Some("user"),
                id: "process/broken-chain-orca",
            },
            user_selector("orca_slicer", "process/differences-orca-right"),
            "orca_slicer",
        ),
    ];

    for (label, left, right, slicer) in cases {
        for extra_args in formats {
            let output = fixture.compare(left, right, &fixture.config_path, extra_args);
            assert_eq!(
                output.status.code(),
                Some(1),
                "{label} {extra_args:?}: broken chain must exit nonzero"
            );
            assert!(
                output.stdout.is_empty(),
                "{label} {extra_args:?}: broken chain must not print a partial comparison result"
            );
            let stderr = String::from_utf8(output.stderr).expect("UTF-8 error output");
            fixture.assert_clean_output(&stderr, &format!("{label} {extra_args:?} stderr"));
            assert!(
                stderr.starts_with("Error [preset]:"),
                "{label} {extra_args:?}: missing structured preset diagnostic: {stderr}"
            );
            assert!(
                stderr.contains(&format!("left preset [{slicer} process process/{label}]")),
                "{label} {extra_args:?}: diagnostic must identify the selected preset: {stderr}"
            );
            assert!(
                stderr.contains("missing parent"),
                "{label} {extra_args:?}: diagnostic must describe the broken chain: {stderr}"
            );
            assert!(!stderr.contains("Differences:"));
            assert!(!stderr.contains("Left:"));
        }
    }
}

#[test]
fn invalid_selection_exits_nonzero_without_partial_result() {
    let fixture = SharedFixtureCopy::new("ambiguous-selection");
    let empty: &[&str] = &[];
    let json_format: &[&str] = &["--format", "json"];
    let formats = [empty, json_format];
    let cases = [
        (
            "ambiguous-duplicate-id-qidi",
            bundled_selector(
                "qidi_studio",
                "QIDIStudio/process/ambiguous-duplicate-id-qidi",
            ),
            user_selector("qidi_studio", "process/differences-qidi-right"),
        ),
        (
            "ambiguous-duplicate-id-orca",
            bundled_selector(
                "orca_slicer",
                "OrcaSlicer/process/ambiguous-duplicate-id-orca",
            ),
            user_selector("orca_slicer", "process/differences-orca-right"),
        ),
    ];

    for (label, left, right) in cases {
        for extra_args in formats {
            let output = fixture.compare(left, right, &fixture.config_path, extra_args);
            assert_eq!(
                output.status.code(),
                Some(1),
                "{label} {extra_args:?}: ambiguous selection must exit nonzero"
            );
            assert!(
                output.stdout.is_empty(),
                "{label} {extra_args:?}: invalid selection must not produce a comparison result"
            );
            let stderr = String::from_utf8(output.stderr).expect("UTF-8 error output");
            fixture.assert_clean_output(&stderr, &format!("{label} {extra_args:?} stderr"));
            assert!(
                stderr.starts_with("Error [preset]:"),
                "{label} {extra_args:?}: missing structured preset diagnostic: {stderr}"
            );
            assert!(
                stderr.contains(
                    "left preset selection: ambiguous profile selection: 2 matching candidates"
                ),
                "{label} {extra_args:?}: unexpected diagnostic: {stderr}"
            );
            assert!(!stderr.contains("Differences:"));
            assert!(!stderr.contains("Left:"));
        }
    }
}

#[test]
fn invalid_synthetic_configuration_exits_nonzero() {
    let fixture = SharedFixtureCopy::new("invalid-config");
    let left = user_selector("qidi_studio", "process/differences-qidi-left");
    let right = user_selector("qidi_studio", "process/differences-qidi-right");
    let format_json: &[&str] = &["--format", "json"];

    let missing_config = fixture.temp_root().join("missing-config.toml");
    let output = fixture.compare(left, right, &missing_config, format_json);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 error output");
    fixture.assert_clean_output(&stderr, "missing config stderr");
    assert!(stderr.starts_with("Error [config_read]:"));
    assert!(stderr.contains("could not read configuration file"));

    let malformed_config = fixture.temp_root().join("malformed-config.toml");
    fs::write(&malformed_config, "[profiles\nbroken = \n").expect("write malformed configuration");
    let output = fixture.compare(left, right, &malformed_config, format_json);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 error output");
    fixture.assert_clean_output(&stderr, "malformed config stderr");
    assert!(stderr.starts_with("Error [config_read]:"));
    assert!(stderr.contains("configuration file is not valid TOML"));

    let invalid_config = fixture.temp_root().join("invalid-profiles-config.toml");
    let qidi_bundled = fixture.fixture_root.join("qidi-bundled");
    let qidi_user = fixture.fixture_root.join("qidi-user");
    let orca_bundled = fixture.fixture_root.join("orca-bundled");
    let orca_user = fixture.fixture_root.join("orca-user");
    fs::write(
        &invalid_config,
        format!(
            "[profiles]\nqidi_studio_roots = [\"{}\", \"{}\"]\norca_slicer_roots = [\"{}\", \"{}\"]\nunknown_field = true\n",
            qidi_bundled.display(),
            qidi_user.display(),
            orca_bundled.display(),
            orca_user.display(),
        ),
    )
    .expect("write invalid profile configuration");
    let output = fixture.compare(left, right, &invalid_config, format_json);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 error output");
    fixture.assert_clean_output(&stderr, "invalid profile config stderr");
    assert!(stderr.starts_with("Error [invalid_profile_config]:"));
    assert!(stderr.contains("profiles configuration has invalid or unknown fields"));
}

const MCP_PROTOCOL_TIMEOUT: Duration = Duration::from_secs(5);

struct McpClient {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Receiver<Result<String, String>>,
    stderr: Option<thread::JoinHandle<String>>,
    next_id: u64,
}

impl McpClient {
    fn start(fixture: &SharedFixtureCopy, config_path: &Path) -> Self {
        let mut child = fixture
            .qidic()
            .args(["serve", "--config"])
            .arg(config_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn qidic serve as a child process");
        let stdin = child.stdin.take().expect("MCP stdin");
        let stdout = child.stdout.take().expect("MCP stdout");
        let stderr = child.stderr.take().expect("MCP stderr");

        let stderr_handle = thread::spawn(move || {
            let mut text = String::new();
            let mut reader = BufReader::new(stderr);
            let _ = reader.read_to_string(&mut text);
            text
        });

        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => {
                        if sender.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(Err(error.to_string()));
                        break;
                    }
                }
            }
        });

        let mut client = Self {
            child: Some(child),
            stdin: Some(stdin),
            lines: receiver,
            stderr: Some(stderr_handle),
            next_id: 1,
        };

        let (initialize, _) = client.request(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "qidi-mcp-compare-test", "version": "0.1.0"}
            }
        }));
        assert_eq!(initialize["id"], 1);
        assert_eq!(initialize["result"]["protocolVersion"], "2025-11-25");
        client.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client.next_id = 2;
        client
    }

    fn send(&mut self, message: Value) {
        let stdin = self.stdin.as_mut().expect("MCP stdin open");
        writeln!(stdin, "{message}").expect("write MCP message");
        stdin.flush().expect("flush MCP message");
    }

    fn request(&mut self, message: Value) -> (Value, String) {
        let expected_id = message["id"].clone();
        self.send(message);
        let deadline = Instant::now() + MCP_PROTOCOL_TIMEOUT;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or(Duration::ZERO);
            match self.lines.recv_timeout(remaining) {
                Ok(Ok(line)) => {
                    let value: Value = serde_json::from_str(line.trim_end())
                        .unwrap_or_else(|error| panic!("non-protocol MCP line {line:?}: {error}"));
                    if value.get("id") == Some(&expected_id) {
                        return (value, line);
                    }
                }
                Ok(Err(error)) => panic!("read MCP stdout: {error}"),
                Err(RecvTimeoutError::Timeout) => {
                    panic!("timed out waiting for MCP response id {expected_id}")
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("MCP server closed before responding to id {expected_id}")
                }
            }
        }
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> (Value, String) {
        let id = self.next_id;
        self.next_id += 1;
        let (response, raw) = self.request(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        }));
        assert!(
            response.get("error").is_none(),
            "unexpected MCP protocol error: {response}"
        );
        (response, raw)
    }

    fn stop(mut self) -> String {
        drop(self.stdin.take());
        let deadline = Instant::now() + MCP_PROTOCOL_TIMEOUT;
        loop {
            if let Some(status) = self
                .child
                .as_mut()
                .expect("MCP child running")
                .try_wait()
                .expect("poll MCP server")
            {
                assert!(status.success(), "MCP server exited with {status:?}");
                self.child.take();
                break;
            }
            assert!(
                Instant::now() < deadline,
                "MCP server did not exit after stdin closed"
            );
            thread::sleep(Duration::from_millis(10));
        }
        let stderr = self
            .stderr
            .take()
            .expect("stderr handle")
            .join()
            .expect("join MCP stderr reader");
        assert!(
            stderr.contains("serving MCP over stdio"),
            "expected startup diagnostic on stderr: {stderr:?}"
        );
        stderr
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.stderr.take() {
            let _ = handle.join();
        }
    }
}

fn selector_value(selector: SelectorSpec) -> Value {
    let mut value = json!({
        "slicer": selector.slicer,
        "kind": selector.kind,
        "id": selector.id
    });
    if let Some(origin) = selector.origin {
        value["origin"] = json!(origin);
    }
    value
}

fn comparison_arguments(left: SelectorSpec, right: SelectorSpec) -> Value {
    json!({
        "left": selector_value(left),
        "right": selector_value(right)
    })
}

fn assert_structured_tool_result(response: &Value, expected: &Value) {
    assert!(
        response.get("error").is_none(),
        "unexpected JSON-RPC error: {response}"
    );
    let result = response["result"].as_object().expect("tool result object");
    assert_eq!(result["isError"], false);
    assert_eq!(&result["structuredContent"], expected);
    let content = result["content"].as_array().expect("tool content array");
    assert_eq!(content.len(), 1);
    let text = content[0]["text"].as_str().expect("tool text content");
    let decoded: Value = serde_json::from_str(text).expect("tool text JSON");
    assert_eq!(&decoded, expected);
}

#[test]
fn mcp_profiles_compare_returns_shared_fixture_differences_without_sentinels() {
    let fixture = SharedFixtureCopy::new("mcp-differences");
    let mut mcp = McpClient::start(&fixture, &fixture.config_path);

    let (list_response, list_raw) = mcp.request(json!({
        "jsonrpc": "2.0",
        "id": 99,
        "method": "tools/list",
        "params": {}
    }));
    let tools = list_response["result"]["tools"]
        .as_array()
        .expect("tools array");
    let compare_tool = tools
        .iter()
        .find(|tool| tool["name"] == json!("profiles_compare"))
        .expect("profiles_compare must be discovered over stdio");
    let schema = compare_tool["inputSchema"]
        .as_object()
        .expect("profiles_compare input schema");
    assert_eq!(
        schema.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        ["additionalProperties", "properties", "required", "type"]
            .into_iter()
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(
        schema["properties"]
            .as_object()
            .expect("schema properties")
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        ["left", "right"].into_iter().collect::<BTreeSet<_>>()
    );
    assert_eq!(schema["additionalProperties"], false);
    fixture.assert_clean_output(&list_raw, "MCP tools/list response");

    for case in &DIFFERENCES_CASES {
        let (response, raw) = mcp.call_tool(
            "profiles_compare",
            comparison_arguments(case.left, case.right),
        );
        fixture.assert_clean_output(&raw, &format!("{} MCP response", case.label));
        let structured = &response["result"]["structuredContent"];
        assert_structured_tool_result(&response, structured);
        assert_eq!(structured["left"]["slicer"], json!(case.left.slicer));
        assert_eq!(structured["left"]["kind"], json!(case.left.kind));
        assert_eq!(structured["left"]["origin"], json!(case.left.origin));
        assert_eq!(structured["left"]["id"], json!(case.left.id));
        assert_eq!(structured["right"]["slicer"], json!(case.right.slicer));
        assert_eq!(structured["right"]["kind"], json!(case.right.kind));
        assert_eq!(structured["right"]["origin"], json!(case.right.origin));
        assert_eq!(structured["right"]["id"], json!(case.right.id));
        let difference_paths: Vec<String> = structured["differences"]
            .as_array()
            .expect("differences array")
            .iter()
            .map(|difference| {
                difference["path"]
                    .as_array()
                    .expect("path array")
                    .iter()
                    .map(|segment| segment.as_str().expect("path segment"))
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .collect();
        assert_eq!(
            difference_paths,
            case.expected_paths
                .iter()
                .map(|path| path.to_string())
                .collect::<Vec<_>>(),
            "{}: unexpected MCP difference ordering",
            case.label
        );
        assert_eq!(
            structured["summary"]["difference_count"],
            json!(case.expected_paths.len())
        );
        assert!(
            structured["diagnostics"]
                .as_array()
                .expect("diagnostics")
                .is_empty()
        );
    }

    let stderr = mcp.stop();
    fixture.assert_clean_output(&stderr, "MCP server stderr");
}

#[test]
fn mcp_profiles_compare_rejects_caller_supplied_locations_and_overrides() {
    let fixture = SharedFixtureCopy::new("mcp-rejections");
    let mut mcp = McpClient::start(&fixture, &fixture.config_path);
    let left = DIFFERENCES_CASES[0].left;
    let right = DIFFERENCES_CASES[0].right;

    let overrides = [
        ("root", json!("/qidi-sentinel-absolute-root/caller-root")),
        (
            "roots",
            json!(["/qidi-sentinel-absolute-root/caller-roots"]),
        ),
        (
            "path",
            json!("/qidi-sentinel-absolute-root/caller-path.json"),
        ),
        ("url", json!("http://sentinel-config-printer.invalid:7125")),
        ("command", json!("sentinel-command-run-slicer")),
        (
            "config",
            json!("/qidi-sentinel-absolute-root/caller-config.toml"),
        ),
        (
            "config_path",
            json!("/qidi-sentinel-absolute-root/caller-config-path.toml"),
        ),
        (
            "profiles",
            json!({"qidi_studio_roots": ["/qidi-sentinel-absolute-root/caller-profiles"]}),
        ),
        (
            "environment",
            json!({"HOME": "/qidi-sentinel-absolute-root/caller-home"}),
        ),
    ];

    for (key, value) in overrides {
        let mut arguments = comparison_arguments(left, right);
        arguments[key] = value.clone();
        let (response, raw) = mcp.call_tool("profiles_compare", arguments);
        fixture.assert_clean_output(&raw, &format!("MCP rejected override {key}"));
        assert!(
            !raw.contains(&value.to_string().trim_matches('"').to_string()),
            "MCP echoed caller-supplied {key}: {raw}"
        );
        assert_eq!(
            response["result"]["isError"], true,
            "override {key} was accepted: {response}"
        );
        assert_eq!(
            response["result"]["structuredContent"]["kind"],
            json!("preset")
        );
        assert_eq!(
            response["result"]["structuredContent"]["message"],
            json!("invalid comparison request: only left and right preset selectors are accepted")
        );
    }

    let nested_arguments = json!({
        "left": {
            "slicer": left.slicer,
            "kind": left.kind,
            "origin": left.origin,
            "id": left.id,
            "path": "/qidi-sentinel-absolute-root/nested-path.json"
        },
        "right": selector_value(right)
    });
    let (nested_response, nested_raw) = mcp.call_tool("profiles_compare", nested_arguments);
    fixture.assert_clean_output(&nested_raw, "MCP rejected nested override");
    assert_eq!(nested_response["result"]["isError"], true);
    assert_eq!(
        nested_response["result"]["structuredContent"]["kind"],
        json!("preset")
    );
    assert!(!nested_raw.contains("nested-path.json"));

    let (valid_response, valid_raw) =
        mcp.call_tool("profiles_compare", comparison_arguments(left, right));
    fixture.assert_clean_output(&valid_raw, "MCP valid comparison after rejections");
    assert_eq!(valid_response["result"]["isError"], false);

    let stderr = mcp.stop();
    fixture.assert_clean_output(&stderr, "MCP server stderr");
}
