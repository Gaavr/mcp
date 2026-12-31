//! Shared offline preset index used by the slicer adapters.
//!
//! Bundled roots use the vendor index layout: top-level JSON files list
//! presets by kind with paths relative to the vendor directory. User roots use
//! `machine`, `process` and `filament` directories directly under the root.
//!
//! Indexed entries are keyed by slicer, kind, origin and a relative identity.
//! Invalid or missing sources are reported per entry as diagnostics that never
//! include absolute paths.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::model::{PresetKind, PresetOrigin, PresetSummary, Slicer};
use crate::roots::ProfileRoot;

const KIND_DIRS: [(PresetKind, &str); 3] = [
    (PresetKind::Machine, "machine"),
    (PresetKind::Process, "process"),
    (PresetKind::Filament, "filament"),
];

const VENDOR_LISTS: [(&str, PresetKind); 3] = [
    ("machine_list", PresetKind::Machine),
    ("process_list", PresetKind::Process),
    ("filament_list", PresetKind::Filament),
];

/// One indexed slicer preset before inheritance is resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub summary: PresetSummary,
    pub inherits: Option<String>,
    pub selectable: bool,
}

/// An indexing problem isolated to one source or preset entry.
///
/// Identities are relative to the profile root and never include absolute
/// paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDiagnostic {
    pub origin: PresetOrigin,
    pub kind: Option<PresetKind>,
    pub id: String,
    pub message: String,
}

/// Index of local presets for one slicer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct PresetIndex {
    entries: Vec<IndexEntry>,
    diagnostics: Vec<IndexDiagnostic>,
}

impl PresetIndex {
    /// Index all existing roots for `slicer` in `roots`.
    ///
    /// Roots for other slicers are ignored. Errors in one vendor index, user
    /// file or preset entry are isolated and do not prevent valid entries from
    /// being indexed.
    pub(crate) fn build(slicer: Slicer, roots: &[ProfileRoot]) -> Self {
        let mut builder = Builder::new(slicer);
        for root in roots {
            if root.slicer != slicer || !root.path.is_dir() {
                continue;
            }
            match root.origin {
                PresetOrigin::Bundled => index_bundled_root(&root.path, &mut builder),
                PresetOrigin::User => index_user_root(&root.path, &mut builder),
            }
        }
        builder.finish()
    }

    /// Every indexed preset, including hidden bases.
    pub(crate) fn entries(&self) -> &[IndexEntry] {
        &self.entries
    }

    /// Isolated indexing diagnostics in stable order.
    pub(crate) fn diagnostics(&self) -> &[IndexDiagnostic] {
        &self.diagnostics
    }

    /// Display summaries for selectable presets in stable order.
    pub(crate) fn summaries(&self) -> Vec<PresetSummary> {
        self.entries
            .iter()
            .filter(|entry| entry.selectable)
            .map(|entry| entry.summary.clone())
            .collect()
    }
}

struct Builder {
    slicer: Slicer,
    entries: Vec<IndexEntry>,
    diagnostics: Vec<IndexDiagnostic>,
    seen: HashSet<(PresetKind, PresetOrigin, String)>,
}

impl Builder {
    fn new(slicer: Slicer) -> Self {
        Self {
            slicer,
            entries: Vec::new(),
            diagnostics: Vec::new(),
            seen: HashSet::new(),
        }
    }

    fn insert(&mut self, origin: PresetOrigin, kind: PresetKind, id: String, parsed: ParsedPreset) {
        let key = (kind, origin, id.clone());
        if !self.seen.insert(key) {
            self.diagnostic(origin, Some(kind), id, "duplicate preset identity");
            return;
        }
        self.entries.push(IndexEntry {
            summary: PresetSummary {
                slicer: self.slicer,
                kind,
                origin,
                id,
                name: parsed.name,
            },
            inherits: parsed.inherits,
            selectable: parsed.selectable,
        });
    }

    fn diagnostic(
        &mut self,
        origin: PresetOrigin,
        kind: Option<PresetKind>,
        id: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.diagnostics.push(IndexDiagnostic {
            origin,
            kind,
            id: id.into(),
            message: message.into(),
        });
    }

    fn finish(mut self) -> PresetIndex {
        self.entries.sort_by(|left, right| {
            (
                kind_rank(left.summary.kind),
                origin_rank(left.summary.origin),
                &left.summary.id,
            )
                .cmp(&(
                    kind_rank(right.summary.kind),
                    origin_rank(right.summary.origin),
                    &right.summary.id,
                ))
        });
        self.diagnostics.sort_by(|left, right| {
            (
                origin_rank(left.origin),
                left.kind.map(kind_rank).unwrap_or(0),
                &left.id,
                &left.message,
            )
                .cmp(&(
                    origin_rank(right.origin),
                    right.kind.map(kind_rank).unwrap_or(0),
                    &right.id,
                    &right.message,
                ))
        });
        PresetIndex {
            entries: self.entries,
            diagnostics: self.diagnostics,
        }
    }
}

struct ParsedPreset {
    name: String,
    inherits: Option<String>,
    selectable: bool,
}

enum PresetFileError {
    Missing,
    Invalid(&'static str),
}

fn index_bundled_root(root: &Path, builder: &mut Builder) {
    let Ok(read_dir) = fs::read_dir(root) else {
        builder.diagnostic(
            PresetOrigin::Bundled,
            None,
            "bundled-root",
            "could not read bundled profile root",
        );
        return;
    };

    let mut files: Vec<PathBuf> = Vec::new();
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension == "json")
        {
            files.push(path);
        }
    }
    files.sort();

    for file in files {
        index_vendor_index(root, &file, builder);
    }
}

fn index_vendor_index(root: &Path, file: &Path, builder: &mut Builder) {
    let stem = file
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("vendor")
        .to_string();
    if stem == "blacklist" {
        return;
    }

    let contents = match fs::read_to_string(file) {
        Ok(contents) => contents,
        Err(_) => {
            builder.diagnostic(
                PresetOrigin::Bundled,
                None,
                stem,
                "could not read vendor index",
            );
            return;
        }
    };
    let value: Value = match serde_json::from_str(&contents) {
        Ok(value) => value,
        Err(_) => {
            builder.diagnostic(
                PresetOrigin::Bundled,
                None,
                stem,
                "vendor index is not valid JSON",
            );
            return;
        }
    };
    let Some(object) = value.as_object() else {
        builder.diagnostic(
            PresetOrigin::Bundled,
            None,
            stem,
            "vendor index must be a JSON object",
        );
        return;
    };

    if !object.contains_key("name")
        && !VENDOR_LISTS
            .iter()
            .any(|(field, _)| object.contains_key(*field))
    {
        return;
    }

    let vendor_name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&stem);
    if !is_simple_name(vendor_name) {
        builder.diagnostic(
            PresetOrigin::Bundled,
            None,
            stem,
            "vendor index has an invalid name",
        );
        return;
    }

    let mut vendor_dir = root.join(vendor_name);
    if !vendor_dir.is_dir() && vendor_name != stem {
        let fallback = root.join(&stem);
        if fallback.is_dir() {
            vendor_dir = fallback;
        }
    }
    if !vendor_dir.is_dir() {
        builder.diagnostic(
            PresetOrigin::Bundled,
            None,
            vendor_name,
            "vendor profile directory is missing",
        );
        return;
    }

    let vendor_relative = vendor_dir
        .strip_prefix(root)
        .unwrap_or_else(|_| Path::new(vendor_name));
    let vendor_id = id_from_relative(vendor_relative);

    for (field, kind) in VENDOR_LISTS {
        let Some(list_value) = object.get(field) else {
            continue;
        };
        let Some(list) = list_value.as_array() else {
            builder.diagnostic(
                PresetOrigin::Bundled,
                Some(kind),
                vendor_id.clone(),
                format!("{field} must be a JSON list"),
            );
            continue;
        };

        for item in list {
            let Some(item) = item.as_object() else {
                builder.diagnostic(
                    PresetOrigin::Bundled,
                    Some(kind),
                    vendor_id.clone(),
                    "preset list entry must be a JSON object",
                );
                continue;
            };
            let entry_name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let fallback_id = format!("{vendor_id}/{}", kind_dir(kind));

            let Some(sub_path) = item.get("sub_path").and_then(Value::as_str) else {
                builder.diagnostic(
                    PresetOrigin::Bundled,
                    Some(kind),
                    fallback_id,
                    "preset entry is missing sub_path",
                );
                continue;
            };
            let Some(clean_sub_path) = safe_relative_path(sub_path) else {
                builder.diagnostic(
                    PresetOrigin::Bundled,
                    Some(kind),
                    fallback_id,
                    "preset path is not a safe relative path",
                );
                continue;
            };

            let relative = vendor_relative.join(&clean_sub_path);
            let id = id_from_relative(&relative);
            let preset_path = vendor_dir.join(&clean_sub_path);
            match load_preset(&preset_path, kind, entry_name) {
                Ok(parsed) => builder.insert(PresetOrigin::Bundled, kind, id, parsed),
                Err(PresetFileError::Missing) => {
                    builder.diagnostic(
                        PresetOrigin::Bundled,
                        Some(kind),
                        id,
                        "preset file is missing",
                    );
                }
                Err(PresetFileError::Invalid(message)) => {
                    builder.diagnostic(PresetOrigin::Bundled, Some(kind), id, message);
                }
            }
        }
    }
}

fn index_user_root(root: &Path, builder: &mut Builder) {
    for (kind, dir_name) in KIND_DIRS {
        let kind_dir = root.join(dir_name);
        let mut files = Vec::new();
        collect_json_files(root, &kind_dir, kind, builder, &mut files);
        files.sort();

        for file in files {
            let Ok(relative) = file.strip_prefix(root) else {
                continue;
            };
            let id = id_from_relative(relative);
            match load_preset(&file, kind, None) {
                Ok(parsed) => builder.insert(PresetOrigin::User, kind, id, parsed),
                Err(PresetFileError::Missing) => {
                    builder.diagnostic(
                        PresetOrigin::User,
                        Some(kind),
                        id,
                        "preset file is missing",
                    );
                }
                Err(PresetFileError::Invalid(message)) => {
                    builder.diagnostic(PresetOrigin::User, Some(kind), id, message);
                }
            }
        }
    }
}

fn collect_json_files(
    root: &Path,
    dir: &Path,
    kind: PresetKind,
    builder: &mut Builder,
    files: &mut Vec<PathBuf>,
) {
    let read_dir = match fs::read_dir(dir) {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(_) => {
            let id = dir
                .strip_prefix(root)
                .map(id_from_relative)
                .unwrap_or_else(|_| kind_dir(kind).to_string());
            builder.diagnostic(
                PresetOrigin::User,
                Some(kind),
                id,
                "could not read user profile directory",
            );
            return;
        }
    };
    let mut entries: Vec<_> = read_dir.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            collect_json_files(root, &path, kind, builder, files);
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|extension| extension == "json")
        {
            files.push(path);
        }
    }
}

fn load_preset(
    path: &Path,
    expected_kind: PresetKind,
    fallback_name: Option<&str>,
) -> Result<ParsedPreset, PresetFileError> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(PresetFileError::Missing);
        }
        Err(_) => {
            return Err(PresetFileError::Invalid("could not read preset file"));
        }
    };
    let value: Value = serde_json::from_str(&contents)
        .map_err(|_| PresetFileError::Invalid("preset file is not valid JSON"))?;
    let object = value.as_object().ok_or(PresetFileError::Invalid(
        "preset file must contain a JSON object",
    ))?;

    let name = match object.get("name") {
        Some(Value::String(name)) if !name.trim().is_empty() => name.clone(),
        Some(Value::String(_)) | Some(Value::Null) | None => match fallback_name {
            Some(name) => name.to_string(),
            None => return Err(PresetFileError::Invalid("preset is missing a name")),
        },
        Some(_) => return Err(PresetFileError::Invalid("preset name must be a string")),
    };

    if let Some(type_value) = object.get("type") {
        let type_name = type_value
            .as_str()
            .ok_or(PresetFileError::Invalid("preset type must be a string"))?;
        let actual_kind = kind_from_type(type_name)
            .ok_or(PresetFileError::Invalid("preset has an unknown type"))?;
        if actual_kind != expected_kind {
            return Err(PresetFileError::Invalid(
                "preset type does not match its location",
            ));
        }
    }

    let inherits = match object.get("inherits") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if name.trim().is_empty() => None,
        Some(Value::String(name)) => Some(name.clone()),
        Some(_) => return Err(PresetFileError::Invalid("preset inherits must be a string")),
    };

    let selectable = match object.get("instantiation") {
        None | Some(Value::Null) => true,
        Some(Value::String(value)) => !value.eq_ignore_ascii_case("false"),
        Some(Value::Bool(value)) => *value,
        Some(_) => {
            return Err(PresetFileError::Invalid(
                "preset instantiation must be a string or boolean",
            ));
        }
    };

    Ok(ParsedPreset {
        name,
        inherits,
        selectable,
    })
}

fn kind_from_type(value: &str) -> Option<PresetKind> {
    match value {
        "machine" => Some(PresetKind::Machine),
        "process" => Some(PresetKind::Process),
        "filament" => Some(PresetKind::Filament),
        _ => None,
    }
}

fn kind_dir(kind: PresetKind) -> &'static str {
    match kind {
        PresetKind::Machine => "machine",
        PresetKind::Process => "process",
        PresetKind::Filament => "filament",
    }
}

fn kind_rank(kind: PresetKind) -> u8 {
    match kind {
        PresetKind::Machine => 0,
        PresetKind::Process => 1,
        PresetKind::Filament => 2,
    }
}

fn origin_rank(origin: PresetOrigin) -> u8 {
    match origin {
        PresetOrigin::Bundled => 0,
        PresetOrigin::User => 1,
    }
}

fn is_simple_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\\')
}

fn safe_relative_path(value: &str) -> Option<PathBuf> {
    let path = Path::new(value);
    if path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            _ => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        return None;
    }
    Some(clean)
}

fn id_from_relative(relative: &Path) -> String {
    let mut parts = Vec::new();
    for component in relative.components() {
        if let Component::Normal(part) = component {
            parts.push(part.to_string_lossy().into_owned());
        }
    }
    let joined = parts.join("/");
    joined
        .strip_suffix(".json")
        .map(str::to_string)
        .unwrap_or(joined)
}
