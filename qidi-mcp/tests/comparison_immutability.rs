//! Fixture immutability checks for offline profile comparison.
//!
//! Every test owns one temporary fixture tree and one synthetic configuration
//! pointing only at its temporary roots, with non-empty explicit roots for both
//! slicers. Snapshots record sorted relative paths, entry types, symlink
//! targets and file bytes before and after a comparison settles.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use qidi_mcp::comparison::handle_comparison;
use qidi_mcp::config::ConfigFile;
use qidi_mcp::model::{
    ComparisonRequest, Error, PresetKind, PresetOrigin, ProfileSelector, Slicer,
};
use qidi_mcp::services::Composition;
use serde_json::{Value, json};

struct OwnedTempDir {
    path: PathBuf,
}

impl OwnedTempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "qidi-mcp-fixture-immutability-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create owned temporary fixture directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for OwnedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct FixtureCase {
    temp: OwnedTempDir,
    qidi_root: PathBuf,
    orca_root: PathBuf,
    config_path: PathBuf,
    request: ComparisonRequest,
}

impl FixtureCase {
    fn root(&self) -> &Path {
        self.temp.path()
    }

    fn assert_explicit_roots(&self) {
        let profiles = ConfigFile::new(self.config_path.clone())
            .profiles()
            .expect("synthetic profile configuration must be valid");
        assert!(!profiles.qidi_studio_roots().is_empty());
        assert!(!profiles.orca_slicer_roots().is_empty());
        assert_eq!(
            profiles.qidi_studio_roots(),
            std::slice::from_ref(&self.qidi_root)
        );
        assert_eq!(
            profiles.orca_slicer_roots(),
            std::slice::from_ref(&self.orca_root)
        );
    }
}

fn selector(slicer: Slicer, id: &str) -> ProfileSelector {
    ProfileSelector {
        slicer,
        kind: PresetKind::Process,
        origin: Some(PresetOrigin::User),
        id: id.to_string(),
    }
}

fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create synthetic fixture directory");
    }
    fs::write(path, value.to_string()).expect("write synthetic fixture file");
}

fn write_config(root: &Path, qidi_root: &Path, orca_root: &Path) -> PathBuf {
    let path = root.join("config.toml");
    let contents = format!(
        "[profiles]\nqidi_studio_roots = [\"{}\"]\norca_slicer_roots = [\"{}\"]\n",
        qidi_root.display(),
        orca_root.display()
    );
    fs::write(&path, contents).expect("write synthetic configuration");
    path
}

fn successful_case() -> FixtureCase {
    let temp = OwnedTempDir::new("success");
    let qidi_root = temp.path().join("synthetic-qidi-root");
    let orca_root = temp.path().join("synthetic-orca-root");

    write_json(
        &qidi_root.join("process/Left.json"),
        &json!({
            "type": "process",
            "name": "Left",
            "from": "User",
            "instantiation": "true",
            "speed": 100
        }),
    );
    write_json(
        &qidi_root.join("process/Base.json"),
        &json!({
            "type": "process",
            "name": "Base",
            "from": "User",
            "instantiation": "false",
            "layer_height": 0.2
        }),
    );
    fs::write(qidi_root.join("nearby.txt"), b"nearby fixture bytes\n")
        .expect("write nearby fixture file");
    symlink("process/Left.json", qidi_root.join("process-link.json"))
        .expect("create fixture symlink");
    write_json(
        &orca_root.join("process/Right.json"),
        &json!({
            "type": "process",
            "name": "Right",
            "from": "User",
            "instantiation": "true",
            "speed": 200
        }),
    );

    let config_path = write_config(temp.path(), &qidi_root, &orca_root);
    let request = ComparisonRequest {
        left: selector(Slicer::QidiStudio, "process/Left"),
        right: selector(Slicer::OrcaSlicer, "process/Right"),
    };

    FixtureCase {
        temp,
        qidi_root,
        orca_root,
        config_path,
        request,
    }
}

fn failing_case() -> FixtureCase {
    let temp = OwnedTempDir::new("failure");
    let qidi_root = temp.path().join("synthetic-qidi-root");
    let orca_root = temp.path().join("synthetic-orca-root");

    write_json(
        &qidi_root.join("process/Broken.json"),
        &json!({
            "type": "process",
            "name": "Broken",
            "from": "User",
            "inherits": "Missing Parent",
            "instantiation": "true",
            "speed": 100
        }),
    );
    fs::write(
        qidi_root.join("nearby.txt"),
        b"nearby failure fixture bytes\n",
    )
    .expect("write nearby fixture file");
    symlink("process/Broken.json", qidi_root.join("broken-link.json"))
        .expect("create fixture symlink");
    write_json(
        &orca_root.join("process/Right.json"),
        &json!({
            "type": "process",
            "name": "Right",
            "from": "User",
            "instantiation": "true",
            "speed": 200
        }),
    );

    let config_path = write_config(temp.path(), &qidi_root, &orca_root);
    let request = ComparisonRequest {
        left: selector(Slicer::QidiStudio, "process/Broken"),
        right: selector(Slicer::OrcaSlicer, "process/Right"),
    };

    FixtureCase {
        temp,
        qidi_root,
        orca_root,
        config_path,
        request,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryType {
    Directory,
    File,
    Symlink,
    Other,
}

impl EntryType {
    fn code(self) -> u8 {
        match self {
            Self::Directory => b'd',
            Self::File => b'f',
            Self::Symlink => b'l',
            Self::Other => b'o',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SnapshotEntry {
    relative_path: PathBuf,
    entry_type: EntryType,
    symlink_target: Option<PathBuf>,
    file_bytes: Option<Vec<u8>>,
}

fn collect_entries(root: &Path, directory: &Path, entries: &mut Vec<SnapshotEntry>) {
    let mut children: Vec<_> = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("read fixture directory {}: {error}", directory.display()))
        .map(|entry| entry.expect("read fixture entry"))
        .collect();
    children.sort_by_key(|entry| entry.file_name());

    for child in children {
        let path = child.path();
        let relative_path = path
            .strip_prefix(root)
            .expect("fixture entry must be under the snapshot root")
            .to_path_buf();
        let metadata = fs::symlink_metadata(&path)
            .unwrap_or_else(|error| panic!("read fixture metadata {}: {error}", path.display()));
        let file_type = metadata.file_type();

        if file_type.is_dir() {
            entries.push(SnapshotEntry {
                relative_path,
                entry_type: EntryType::Directory,
                symlink_target: None,
                file_bytes: None,
            });
            collect_entries(root, &path, entries);
        } else if file_type.is_file() {
            let bytes = fs::read(&path)
                .unwrap_or_else(|error| panic!("read fixture file {}: {error}", path.display()));
            entries.push(SnapshotEntry {
                relative_path,
                entry_type: EntryType::File,
                symlink_target: None,
                file_bytes: Some(bytes),
            });
        } else if file_type.is_symlink() {
            let target = fs::read_link(&path)
                .unwrap_or_else(|error| panic!("read fixture symlink {}: {error}", path.display()));
            entries.push(SnapshotEntry {
                relative_path,
                entry_type: EntryType::Symlink,
                symlink_target: Some(target),
                file_bytes: None,
            });
        } else {
            entries.push(SnapshotEntry {
                relative_path,
                entry_type: EntryType::Other,
                symlink_target: None,
                file_bytes: None,
            });
        }
    }
}

fn snapshot_tree(root: &Path) -> Vec<SnapshotEntry> {
    let mut entries = Vec::new();
    collect_entries(root, root, &mut entries);
    entries.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    entries
}

fn push_length_prefixed(buffer: &mut Vec<u8>, bytes: &[u8]) {
    buffer.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    buffer.extend_from_slice(bytes);
}

fn encode_snapshot(entries: &[SnapshotEntry]) -> Vec<u8> {
    let mut buffer = Vec::new();
    push_length_prefixed(&mut buffer, &(entries.len() as u64).to_le_bytes());
    for entry in entries {
        push_length_prefixed(&mut buffer, entry.relative_path.as_os_str().as_bytes());
        buffer.push(entry.entry_type.code());
        match &entry.symlink_target {
            Some(target) => {
                buffer.push(1);
                push_length_prefixed(&mut buffer, target.as_os_str().as_bytes());
            }
            None => buffer.push(0),
        }
        match &entry.file_bytes {
            Some(bytes) => {
                buffer.push(1);
                push_length_prefixed(&mut buffer, bytes);
            }
            None => buffer.push(0),
        }
    }
    buffer
}

fn paths(entries: &[SnapshotEntry]) -> Vec<&Path> {
    entries
        .iter()
        .map(|entry| entry.relative_path.as_path())
        .collect()
}

fn entry_types(entries: &[SnapshotEntry]) -> Vec<EntryType> {
    entries.iter().map(|entry| entry.entry_type).collect()
}

fn symlink_targets(entries: &[SnapshotEntry]) -> Vec<Option<&Path>> {
    entries
        .iter()
        .map(|entry| entry.symlink_target.as_deref())
        .collect()
}

fn file_bytes(entries: &[SnapshotEntry]) -> Vec<Option<&[u8]>> {
    entries
        .iter()
        .map(|entry| entry.file_bytes.as_deref())
        .collect()
}

fn assert_tree_unchanged(
    context: &str,
    before: &[SnapshotEntry],
    before_bytes: &[u8],
    after: &[SnapshotEntry],
    after_bytes: &[u8],
) {
    assert_eq!(
        paths(before),
        paths(after),
        "{context}: fixture paths changed; entries were added, removed, renamed or moved"
    );
    assert_eq!(
        entry_types(before),
        entry_types(after),
        "{context}: fixture entry types changed"
    );
    assert_eq!(
        symlink_targets(before),
        symlink_targets(after),
        "{context}: fixture symlink targets changed"
    );
    assert_eq!(
        file_bytes(before),
        file_bytes(after),
        "{context}: fixture file bytes changed"
    );
    assert_eq!(before, after, "{context}: fixture tree snapshot changed");
    assert_eq!(
        before_bytes, after_bytes,
        "{context}: fixture tree snapshot bytes differ"
    );
}

fn assert_snapshot_captures_case(
    case: &FixtureCase,
    expected_symlink: &Path,
    expected_file: &Path,
) {
    let snapshot = snapshot_tree(case.root());
    assert!(
        snapshot
            .iter()
            .any(|entry| entry.entry_type == EntryType::Directory),
        "snapshot must include directories"
    );
    let file = snapshot
        .iter()
        .find(|entry| entry.entry_type == EntryType::File && entry.relative_path == expected_file)
        .expect("snapshot must include fixture preset file");
    assert!(
        file.file_bytes
            .as_ref()
            .is_some_and(|bytes| !bytes.is_empty()),
        "snapshot must include file bytes"
    );
    let link = snapshot
        .iter()
        .find(|entry| entry.entry_type == EntryType::Symlink)
        .expect("snapshot must include fixture symlink");
    assert_eq!(link.relative_path, expected_symlink);
    assert!(
        link.symlink_target.is_some(),
        "snapshot must include symlink target"
    );
}

#[test]
fn successful_comparison_leaves_owned_fixture_tree_byte_identical() {
    let case = successful_case();
    case.assert_explicit_roots();
    assert_snapshot_captures_case(
        &case,
        Path::new("synthetic-qidi-root/process-link.json"),
        Path::new("synthetic-qidi-root/process/Left.json"),
    );
    let link = snapshot_tree(case.root())
        .into_iter()
        .find(|entry| entry.entry_type == EntryType::Symlink)
        .expect("fixture symlink must be recorded");
    assert_eq!(
        link.symlink_target.as_deref(),
        Some(Path::new("process/Left.json"))
    );

    let before = snapshot_tree(case.root());
    let before_bytes = encode_snapshot(&before);

    let composition = Composition::production(case.config_path.clone());
    let result = handle_comparison(&composition.comparison_service(), &case.request)
        .expect("successful comparison must complete");

    assert_eq!(result.left.name, "Left");
    assert_eq!(result.right.name, "Right");
    assert_eq!(result.summary.difference_count, 1);

    let after = snapshot_tree(case.root());
    let after_bytes = encode_snapshot(&after);
    assert_tree_unchanged(
        "successful comparison",
        &before,
        &before_bytes,
        &after,
        &after_bytes,
    );
}

#[test]
fn failing_comparison_leaves_owned_fixture_tree_byte_identical() {
    let case = failing_case();
    case.assert_explicit_roots();
    assert_snapshot_captures_case(
        &case,
        Path::new("synthetic-qidi-root/broken-link.json"),
        Path::new("synthetic-qidi-root/process/Broken.json"),
    );
    let link = snapshot_tree(case.root())
        .into_iter()
        .find(|entry| entry.entry_type == EntryType::Symlink)
        .expect("fixture symlink must be recorded");
    assert_eq!(
        link.symlink_target.as_deref(),
        Some(Path::new("process/Broken.json"))
    );

    let before = snapshot_tree(case.root());
    let before_bytes = encode_snapshot(&before);

    let composition = Composition::production(case.config_path.clone());
    let error = handle_comparison(&composition.comparison_service(), &case.request)
        .expect_err("comparison with a missing parent must fail");
    assert!(
        matches!(&error, Error::Preset { .. }),
        "missing parent must fail as a preset error, got {error:?}"
    );
    assert!(
        error.message().contains("missing parent"),
        "unexpected failure message: {}",
        error.message()
    );

    let after = snapshot_tree(case.root());
    let after_bytes = encode_snapshot(&after);
    assert_tree_unchanged(
        "failing comparison",
        &before,
        &before_bytes,
        &after,
        &after_bytes,
    );
}

#[test]
fn tree_snapshot_detects_file_byte_and_entry_changes() {
    let temp = OwnedTempDir::new("snapshot-control");
    let fixture_dir = temp.path().join("fixture");
    fs::create_dir_all(fixture_dir.join("process")).expect("create snapshot fixture directory");
    fs::write(fixture_dir.join("process/A.json"), b"first").expect("write snapshot fixture file");
    symlink("process/A.json", fixture_dir.join("link.json")).expect("create snapshot symlink");

    let before = snapshot_tree(temp.path());
    let before_bytes = encode_snapshot(&before);

    fs::write(fixture_dir.join("process/A.json"), b"second").expect("modify snapshot fixture");
    let modified_bytes = encode_snapshot(&snapshot_tree(temp.path()));
    assert_ne!(
        before_bytes, modified_bytes,
        "snapshot must detect file byte changes"
    );

    fs::write(fixture_dir.join("process/A.json"), b"first").expect("restore snapshot fixture");
    fs::write(fixture_dir.join("extra.txt"), b"extra").expect("add snapshot fixture entry");
    let added = snapshot_tree(temp.path());
    assert_ne!(
        paths(&before),
        paths(&added),
        "snapshot must detect added entries"
    );
}
