//! Shared offline preset index used by the slicer adapters.
//!
//! Bundled roots use the vendor index layout: top-level JSON files list
//! presets by kind with paths relative to the vendor directory. User roots use
//! `machine`, `process` and `filament` directories directly under the root.
//!
//! Indexed entries are keyed by slicer, kind, origin and a relative identity.
//! Inheritance chains are validated within a slicer using a visiting set and a
//! cache, including shared bases and child overrides. Invalid or missing
//! sources and broken inheritance chains are reported per entry as diagnostics
//! that never include absolute paths or raw configuration.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value};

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

const METADATA_KEYS: [&str; 7] = [
    "type",
    "name",
    "from",
    "inherits",
    "instantiation",
    "setting_id",
    "filament_id",
];

/// One indexed slicer preset with its resolved inheritance status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub summary: PresetSummary,
    pub inherits: Option<String>,
    pub selectable: bool,
    /// Whether the complete inheritance chain resolved without errors.
    pub resolved: bool,
    /// Validation failure message for this entry, if resolution failed.
    pub(crate) failure: Option<String>,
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

/// A parsed preset candidate before duplicate identities are collapsed.
///
/// Selector resolution counts every matching candidate across all roots, so
/// candidates keep duplicates that the collapsed listing index omits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SelectorCandidate {
    pub summary: PresetSummary,
    pub selectable: bool,
    /// Position of this candidate's validated record in the sorted record slice.
    pub record_index: usize,
}

/// Final validation state of one parsed preset record.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolution {
    Pending,
    Resolved,
    Failed(String),
}

/// One parsed preset with its validated inheritance link and optional body.
///
/// Every candidate, including duplicate identities, keeps its own record so
/// root order never selects a parent or selected candidate's body.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PresetRecord {
    summary: PresetSummary,
    inherits: Option<String>,
    selectable: bool,
    resolution: Resolution,
    /// Position of the validated parent in the final sorted record slice.
    parent: Option<usize>,
    /// Parsed preset body, present only when values were requested.
    values: Option<Map<String, Value>>,
}

/// Index of local presets for one slicer.
///
/// Equality includes retained preset bodies, so an index that can merge
/// effective values never compares equal to one that cannot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PresetIndex {
    entries: Vec<IndexEntry>,
    diagnostics: Vec<IndexDiagnostic>,
    candidates: Vec<SelectorCandidate>,
    records: Vec<PresetRecord>,
}

impl PresetIndex {
    /// Index all existing roots for `slicer` in `roots`.
    ///
    /// Roots for other slicers are ignored. Errors in one vendor index, user
    /// file or preset entry are isolated and do not prevent valid entries from
    /// being indexed.
    pub(crate) fn build(slicer: Slicer, roots: &[ProfileRoot]) -> Self {
        Self::build_internal(slicer, roots, false)
    }

    /// Index all existing roots for `slicer`, retaining parsed preset bodies so
    /// effective values can be merged.
    pub(crate) fn build_with_values(slicer: Slicer, roots: &[ProfileRoot]) -> Self {
        Self::build_internal(slicer, roots, true)
    }

    fn build_internal(slicer: Slicer, roots: &[ProfileRoot], retain_values: bool) -> Self {
        let mut builder = Builder::new(slicer, retain_values);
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
            .filter(|entry| entry.selectable && entry.resolved)
            .map(|entry| entry.summary.clone())
            .collect()
    }

    /// Every parsed preset candidate, including duplicate identities.
    pub(crate) fn selector_candidates(&self) -> &[SelectorCandidate] {
        &self.candidates
    }

    /// Validation failure message for one sorted preset record, if any.
    pub(crate) fn preset_failure(&self, record_index: usize) -> Option<&str> {
        match &self.records.get(record_index)?.resolution {
            Resolution::Failed(message) => Some(message.as_str()),
            Resolution::Pending | Resolution::Resolved => None,
        }
    }

    /// Merge the validated inheritance chain for one preset record.
    ///
    /// Returns `None` when the record is unknown, its inheritance validation
    /// failed, its preset body was not retained, or its chain cannot be
    /// followed by validated parent links. No partial result is produced.
    pub(crate) fn effective_values(&self, record_index: usize) -> Option<Value> {
        let record = self.records.get(record_index)?;
        if !matches!(record.resolution, Resolution::Resolved) {
            return None;
        }
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        let mut current = record_index;
        loop {
            if !visited.insert(current) {
                return None;
            }
            let member = self.records.get(current)?;
            if !matches!(member.resolution, Resolution::Resolved) {
                return None;
            }
            chain.push(current);
            match (member.inherits.as_deref(), member.parent) {
                (Some(_), Some(parent)) => current = parent,
                (None, None) => break,
                _ => return None,
            }
        }
        let mut effective = Map::new();
        for member_index in chain.into_iter().rev() {
            let object = self.records.get(member_index)?.values.as_ref()?;
            for (key, value) in object {
                if METADATA_KEYS.contains(&key.as_str()) {
                    continue;
                }
                merge_entry(&mut effective, key, value);
            }
        }
        Some(Value::Object(effective))
    }
}

fn merge_entry(effective: &mut Map<String, Value>, key: &str, value: &Value) {
    match (effective.get_mut(key), value) {
        (Some(Value::Object(base)), Value::Object(overlay)) => merge_objects(base, overlay),
        _ => {
            effective.insert(key.to_string(), value.clone());
        }
    }
}

fn merge_objects(base: &mut Map<String, Value>, overlay: &Map<String, Value>) {
    for (key, value) in overlay {
        merge_entry(base, key, value);
    }
}

struct Builder {
    slicer: Slicer,
    retain_values: bool,
    records: Vec<PresetRecord>,
    diagnostics: Vec<IndexDiagnostic>,
    seen: HashSet<(PresetKind, PresetOrigin, String)>,
}

impl Builder {
    fn new(slicer: Slicer, retain_values: bool) -> Self {
        Self {
            slicer,
            retain_values,
            records: Vec::new(),
            diagnostics: Vec::new(),
            seen: HashSet::new(),
        }
    }

    fn insert(&mut self, origin: PresetOrigin, kind: PresetKind, id: String, parsed: ParsedPreset) {
        let ParsedPreset {
            name,
            inherits,
            selectable,
            values,
        } = parsed;
        let summary = PresetSummary {
            slicer: self.slicer,
            kind,
            origin,
            id: id.clone(),
            name,
        };

        let key = (kind, origin, id.clone());
        if !self.seen.insert(key) {
            self.diagnostic(origin, Some(kind), id, "duplicate preset identity");
        }
        self.records.push(PresetRecord {
            summary,
            inherits,
            selectable,
            resolution: Resolution::Pending,
            parent: None,
            values: if self.retain_values {
                Some(values)
            } else {
                None
            },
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
        resolve_records(&mut self.records, &mut self.diagnostics);

        let mut order: Vec<usize> = (0..self.records.len()).collect();
        order.sort_by(|&left, &right| {
            let left_record = &self.records[left];
            let right_record = &self.records[right];
            (
                kind_rank(left_record.summary.kind),
                origin_rank(left_record.summary.origin),
                left_record.summary.id.as_str(),
                !left_record.selectable,
                left_record.summary.name.as_str(),
                left_record.inherits.as_deref(),
            )
                .cmp(&(
                    kind_rank(right_record.summary.kind),
                    origin_rank(right_record.summary.origin),
                    right_record.summary.id.as_str(),
                    !right_record.selectable,
                    right_record.summary.name.as_str(),
                    right_record.inherits.as_deref(),
                ))
                .then_with(|| compare_record_values(&left_record.values, &right_record.values))
        });
        let mut position_of = vec![0usize; self.records.len()];
        for (new_index, &old_index) in order.iter().enumerate() {
            position_of[old_index] = new_index;
        }
        let mut slots: Vec<Option<PresetRecord>> = self.records.into_iter().map(Some).collect();
        let mut records = Vec::with_capacity(slots.len());
        for old_index in order {
            let mut record = slots[old_index]
                .take()
                .expect("ordered record slot is present");
            record.parent = record.parent.map(|parent| position_of[parent]);
            records.push(record);
        }

        let mut entries = Vec::new();
        let mut previous_identity: Option<(PresetKind, PresetOrigin, String)> = None;
        for record in &records {
            let identity = (
                record.summary.kind,
                record.summary.origin,
                record.summary.id.clone(),
            );
            if previous_identity.as_ref() == Some(&identity) {
                continue;
            }
            previous_identity = Some(identity);
            let (resolved, failure) = match &record.resolution {
                Resolution::Resolved => (true, None),
                Resolution::Failed(message) => (false, Some(message.clone())),
                Resolution::Pending => {
                    unreachable!("record validation settles before index construction")
                }
            };
            entries.push(IndexEntry {
                summary: record.summary.clone(),
                inherits: record.inherits.clone(),
                selectable: record.selectable,
                resolved,
                failure,
            });
        }

        let mut candidates: Vec<SelectorCandidate> = records
            .iter()
            .enumerate()
            .map(|(record_index, record)| SelectorCandidate {
                summary: record.summary.clone(),
                selectable: record.selectable,
                record_index,
            })
            .collect();
        candidates.sort_by(|left, right| {
            (
                kind_rank(left.summary.kind),
                origin_rank(left.summary.origin),
                left.summary.id.as_str(),
                left.summary.name.as_str(),
                left.selectable,
                left.record_index,
            )
                .cmp(&(
                    kind_rank(right.summary.kind),
                    origin_rank(right.summary.origin),
                    right.summary.id.as_str(),
                    right.summary.name.as_str(),
                    right.selectable,
                    right.record_index,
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
            entries,
            diagnostics: self.diagnostics,
            candidates,
            records,
        }
    }
}

fn compare_record_values(
    left: &Option<Map<String, Value>>,
    right: &Option<Map<String, Value>>,
) -> std::cmp::Ordering {
    let left = left
        .as_ref()
        .and_then(|object| serde_json::to_string(object).ok());
    let right = right
        .as_ref()
        .and_then(|object| serde_json::to_string(object).ok());
    left.cmp(&right)
}

#[derive(Debug, Clone)]
enum ResolveFailure {
    /// A cyclic chain. `stack_position` marks where the cycle starts in the
    /// resolver stack for a failure found during the current traversal; cached
    /// cycles use `None` so ancestors outside that traversal stay invalid
    /// parents.
    Cycle {
        stack_position: Option<usize>,
    },
    Missing {
        parent: String,
    },
    Ambiguous {
        parent: String,
    },
    InvalidParent {
        parent: String,
    },
}

impl ResolveFailure {
    fn message(&self) -> String {
        match self {
            Self::Cycle { .. } => "preset has a cyclic inheritance chain".to_string(),
            Self::Missing { parent } => {
                format!(
                    "preset inherits from missing parent: {}",
                    safe_parent_label(parent)
                )
            }
            Self::Ambiguous { parent } => {
                format!(
                    "preset inherits from ambiguous parent: {}",
                    safe_parent_label(parent)
                )
            }
            Self::InvalidParent { parent } => {
                format!(
                    "preset inherits from invalid parent: {}",
                    safe_parent_label(parent)
                )
            }
        }
    }

    fn into_cached(self) -> Self {
        match self {
            Self::Cycle { .. } => Self::Cycle {
                stack_position: None,
            },
            other => other,
        }
    }
}

fn resolve_records(records: &mut [PresetRecord], diagnostics: &mut Vec<IndexDiagnostic>) {
    let (results, parents) = {
        let mut resolver = Resolver::new(records, diagnostics);
        let results = resolver.resolve_all();
        let parents = resolver.parents.clone();
        (results, parents)
    };
    for ((record, result), parent) in records.iter_mut().zip(results).zip(parents) {
        record.resolution = match result {
            Ok(()) => Resolution::Resolved,
            Err(failure) => Resolution::Failed(failure.message()),
        };
        record.parent = parent;
    }
}

enum ResolutionState {
    Pending,
    Visiting,
    Done(Result<(), ResolveFailure>),
}

struct Resolver<'a> {
    records: &'a [PresetRecord],
    by_name: HashMap<(PresetKind, String), Vec<usize>>,
    states: Vec<ResolutionState>,
    parents: Vec<Option<usize>>,
    stack: Vec<usize>,
    diagnostics: &'a mut Vec<IndexDiagnostic>,
}

impl<'a> Resolver<'a> {
    fn new(records: &'a [PresetRecord], diagnostics: &'a mut Vec<IndexDiagnostic>) -> Self {
        let mut by_name: HashMap<(PresetKind, String), Vec<usize>> = HashMap::new();
        for (index, record) in records.iter().enumerate() {
            by_name
                .entry((record.summary.kind, record.summary.name.clone()))
                .or_default()
                .push(index);
        }
        let states = records.iter().map(|_| ResolutionState::Pending).collect();
        let parents = records.iter().map(|_| None).collect();
        Self {
            records,
            by_name,
            states,
            parents,
            stack: Vec::new(),
            diagnostics,
        }
    }

    fn resolve_all(&mut self) -> Vec<Result<(), ResolveFailure>> {
        (0..self.records.len())
            .map(|index| self.resolve_entry(index))
            .collect()
    }

    fn resolve_entry(&mut self, index: usize) -> Result<(), ResolveFailure> {
        if let ResolutionState::Done(result) = &self.states[index] {
            return result.clone().map_err(ResolveFailure::into_cached);
        }
        if matches!(self.states[index], ResolutionState::Visiting) {
            // A back edge closes the cycle formed by the current stack suffix.
            let stack_position = self.stack.iter().position(|&node| node == index);
            return Err(ResolveFailure::Cycle { stack_position });
        }

        self.states[index] = ResolutionState::Visiting;
        self.stack.push(index);

        let record = &self.records[index];
        let kind = record.summary.kind;
        let own_name = record.summary.name.clone();
        let inherits = record.inherits.clone();

        let result = match inherits {
            None => Ok(()),
            Some(parent_name) => {
                let candidates: Vec<usize> = self
                    .by_name
                    .get(&(kind, parent_name.clone()))
                    .map(|indices| {
                        indices
                            .iter()
                            .copied()
                            .filter(|&candidate| candidate != index)
                            .collect()
                    })
                    .unwrap_or_default();

                if candidates.is_empty() {
                    if parent_name == own_name {
                        Err(ResolveFailure::Cycle {
                            stack_position: self.stack.len().checked_sub(1),
                        })
                    } else {
                        Err(ResolveFailure::Missing {
                            parent: parent_name,
                        })
                    }
                } else if candidates.len() > 1 {
                    Err(ResolveFailure::Ambiguous {
                        parent: parent_name,
                    })
                } else {
                    let parent_index = candidates[0];
                    self.parents[index] = Some(parent_index);
                    match self.resolve_entry(parent_index) {
                        Ok(()) => Ok(()),
                        Err(ResolveFailure::Cycle {
                            stack_position: Some(cycle_start),
                        }) if self.stack.len().saturating_sub(1) >= cycle_start => {
                            Err(ResolveFailure::Cycle {
                                stack_position: Some(cycle_start),
                            })
                        }
                        Err(_) => Err(ResolveFailure::InvalidParent {
                            parent: parent_name,
                        }),
                    }
                }
            }
        };

        self.stack.pop();
        if let Err(failure) = &result {
            let summary = self.records[index].summary.clone();
            self.diagnostics.push(IndexDiagnostic {
                origin: summary.origin,
                kind: Some(summary.kind),
                id: summary.id,
                message: failure.message(),
            });
        }
        self.states[index] = ResolutionState::Done(result.clone());
        result
    }
}

#[derive(Debug)]
struct ParsedPreset {
    name: String,
    inherits: Option<String>,
    selectable: bool,
    values: Map<String, Value>,
}

#[derive(Debug)]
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
    parse_preset(&contents, expected_kind, fallback_name)
}

fn parse_preset(
    contents: &str,
    expected_kind: PresetKind,
    fallback_name: Option<&str>,
) -> Result<ParsedPreset, PresetFileError> {
    let value: Value = serde_json::from_str(contents)
        .map_err(|_| PresetFileError::Invalid("preset file is not valid JSON"))?;
    let Value::Object(object) = value else {
        return Err(PresetFileError::Invalid(
            "preset file must contain a JSON object",
        ));
    };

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
        Some(Value::String(name)) if is_simple_name(name) => Some(name.clone()),
        Some(Value::String(_)) => {
            return Err(PresetFileError::Invalid(
                "preset inherits must be a safe display name",
            ));
        }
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
        values: object,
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
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(char::is_control)
}

fn safe_parent_label(parent: &str) -> &str {
    if is_simple_name(parent) {
        parent
    } else {
        "invalid reference"
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "qidi-mcp-index-test-{}-{label}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp directory");
            Self { path }
        }
    }

    impl Drop for TempRoot {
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

    fn entry(origin: PresetOrigin, id: &str, name: &str, inherits: Option<&str>) -> IndexEntry {
        IndexEntry {
            summary: PresetSummary {
                slicer: Slicer::OrcaSlicer,
                kind: PresetKind::Process,
                origin,
                id: id.to_string(),
                name: name.to_string(),
            },
            inherits: inherits.map(str::to_string),
            selectable: true,
            resolved: false,
            failure: None,
        }
    }

    fn build_index(entries: Vec<IndexEntry>, objects: Vec<Value>) -> PresetIndex {
        assert_eq!(entries.len(), objects.len());
        let values = objects
            .into_iter()
            .map(|value| value.as_object().expect("object").clone());
        let mut records: Vec<PresetRecord> = entries
            .into_iter()
            .zip(values)
            .map(|(entry, values)| PresetRecord {
                summary: entry.summary,
                inherits: entry.inherits,
                selectable: entry.selectable,
                resolution: Resolution::Pending,
                parent: None,
                values: Some(values),
            })
            .collect();
        let mut diagnostics = Vec::new();
        resolve_records(&mut records, &mut diagnostics);
        let entries = records
            .iter()
            .map(|record| {
                let (resolved, failure) = match &record.resolution {
                    Resolution::Resolved => (true, None),
                    Resolution::Failed(message) => (false, Some(message.clone())),
                    Resolution::Pending => panic!("record validation must settle"),
                };
                IndexEntry {
                    summary: record.summary.clone(),
                    inherits: record.inherits.clone(),
                    selectable: record.selectable,
                    resolved,
                    failure,
                }
            })
            .collect();
        PresetIndex {
            entries,
            diagnostics,
            candidates: Vec::new(),
            records,
        }
    }

    fn index_of(index: &PresetIndex, summary: &PresetSummary) -> usize {
        index
            .entries
            .iter()
            .position(|entry| entry.summary == *summary)
            .expect("entry exists")
    }

    fn effective(index: &PresetIndex, summary: &PresetSummary) -> Value {
        index
            .effective_values(index_of(index, summary))
            .expect("validated chain yields effective values")
    }

    #[test]
    fn effective_values_follow_inherits_links_and_exclude_only_top_level_metadata() {
        let base = entry(PresetOrigin::User, "process/Base", "Base", None);
        let middle = entry(PresetOrigin::User, "process/Middle", "Middle", Some("Base"));
        let child = entry(PresetOrigin::User, "process/Child", "Child", Some("Middle"));
        let child_summary = child.summary.clone();
        let nested_meta = json!({
            "type": "nested-type",
            "name": "nested-name",
            "from": "nested-from",
            "inherits": "nested-inherits",
            "instantiation": "nested-instantiation",
            "setting_id": "nested-setting",
            "filament_id": "nested-filament"
        });
        let index = build_index(
            vec![child, middle, base],
            vec![
                json!({
                    "type": "process",
                    "name": "Child",
                    "from": "User",
                    "inherits": "Middle",
                    "instantiation": "true",
                    "setting_id": "child-setting",
                    "filament_id": "child-filament",
                    "speed": 200,
                    "layers": { "pattern": "lines", "meta": { "type": "child-nested-type" } },
                    "child_only": true
                }),
                json!({
                    "type": "process",
                    "name": "Middle",
                    "from": "User",
                    "inherits": "Base",
                    "instantiation": "true",
                    "setting_id": "middle-setting",
                    "filament_id": "middle-filament",
                    "speed": 150,
                    "layers": { "count": 4, "extra": true },
                    "custom": "middle"
                }),
                json!({
                    "type": "process",
                    "name": "Base",
                    "from": "User",
                    "inherits": null,
                    "instantiation": "false",
                    "setting_id": "base-setting",
                    "filament_id": "base-filament",
                    "speed": 100,
                    "layers": {
                        "count": 3,
                        "pattern": "grid",
                        "meta": nested_meta
                    },
                    "custom": "base",
                    "keep": { "a": 1 }
                }),
            ],
        );

        let values = effective(&index, &child_summary);
        let object = values.as_object().expect("effective object");
        for metadata in METADATA_KEYS {
            assert!(
                !object.contains_key(metadata),
                "top-level metadata key must be excluded: {metadata}"
            );
        }
        assert_eq!(
            values,
            json!({
                "speed": 200,
                "layers": {
                    "count": 4,
                    "pattern": "lines",
                    "extra": true,
                    "meta": {
                        "type": "child-nested-type",
                        "name": "nested-name",
                        "from": "nested-from",
                        "inherits": "nested-inherits",
                        "instantiation": "nested-instantiation",
                        "setting_id": "nested-setting",
                        "filament_id": "nested-filament"
                    }
                },
                "custom": "middle",
                "keep": { "a": 1 },
                "child_only": true
            })
        );
    }

    #[test]
    fn effective_values_replace_scalars_nulls_arrays_and_mismatched_types_whole() {
        let base = entry(PresetOrigin::User, "process/Base", "Base", None);
        let child = entry(PresetOrigin::User, "process/Child", "Child", Some("Base"));
        let child_summary = child.summary.clone();
        let index = build_index(
            vec![child, base],
            vec![
                json!({
                    "type": "process",
                    "name": "Child",
                    "scalar": 2,
                    "null_override": null,
                    "array": ["c"],
                    "empty_array": [],
                    "object_to_scalar": "now-scalar",
                    "scalar_to_object": { "new": true },
                    "object_to_array": [1, 2],
                    "null_before": "set"
                }),
                json!({
                    "type": "process",
                    "name": "Base",
                    "scalar": 1,
                    "null_override": "inherited",
                    "null_inherited": null,
                    "array": ["a", "b"],
                    "empty_array": [1, 2],
                    "object_to_scalar": { "x": 1 },
                    "scalar_to_object": 3,
                    "object_to_array": { "keep": 1 },
                    "omitted": "base",
                    "merged_object": { "count": 1, "untouched": null }
                }),
            ],
        );

        let values = effective(&index, &child_summary);
        assert_eq!(
            values,
            json!({
                "scalar": 2,
                "null_override": null,
                "null_inherited": null,
                "array": ["c"],
                "empty_array": [],
                "object_to_scalar": "now-scalar",
                "scalar_to_object": { "new": true },
                "object_to_array": [1, 2],
                "null_before": "set",
                "omitted": "base",
                "merged_object": { "count": 1, "untouched": null }
            })
        );
    }

    #[test]
    fn failed_validation_yields_no_effective_values() {
        let broken = entry(
            PresetOrigin::User,
            "process/Broken",
            "Broken",
            Some("Missing Parent"),
        );
        let summary = broken.summary.clone();
        let index = build_index(
            vec![broken],
            vec![json!({
                "type": "process",
                "name": "Broken",
                "inherits": "Missing Parent",
                "speed": 100
            })],
        );
        assert_eq!(index.effective_values(index_of(&index, &summary)), None);

        let parent = entry(
            PresetOrigin::User,
            "process/Invalid Parent",
            "Invalid Parent",
            Some("Missing Grandparent"),
        );
        let broken_child = entry(
            PresetOrigin::User,
            "process/Child",
            "Child",
            Some("Invalid Parent"),
        );
        let child_summary = broken_child.summary.clone();
        let index = build_index(
            vec![broken_child, parent],
            vec![
                json!({
                    "type": "process",
                    "name": "Child",
                    "inherits": "Invalid Parent",
                    "child": true
                }),
                json!({
                    "type": "process",
                    "name": "Invalid Parent",
                    "inherits": "Missing Grandparent",
                    "parent": true
                }),
            ],
        );
        assert_eq!(
            index.effective_values(index_of(&index, &child_summary)),
            None
        );
    }

    #[test]
    fn parent_lookup_uses_only_same_kind_links_and_rejects_ambiguity() {
        let mut machine_parent = entry(PresetOrigin::User, "machine/Shared", "Shared", None);
        machine_parent.summary.kind = PresetKind::Machine;
        let cross_kind_child = entry(PresetOrigin::User, "process/Child", "Child", Some("Shared"));
        let cross_kind_summary = cross_kind_child.summary.clone();
        let index = build_index(
            vec![cross_kind_child, machine_parent],
            vec![
                json!({
                    "type": "process",
                    "name": "Child",
                    "inherits": "Shared",
                    "speed": 100
                }),
                json!({
                    "type": "machine",
                    "name": "Shared",
                    "from": "User"
                }),
            ],
        );
        assert_eq!(
            index.effective_values(index_of(&index, &cross_kind_summary)),
            None
        );

        let first = entry(PresetOrigin::Bundled, "process/Shared One", "Shared", None);
        let second = entry(PresetOrigin::User, "process/Shared Two", "Shared", None);
        let ambiguous_child = entry(
            PresetOrigin::User,
            "process/Ambiguous",
            "Ambiguous",
            Some("Shared"),
        );
        let ambiguous_summary = ambiguous_child.summary.clone();
        let index = build_index(
            vec![ambiguous_child, first, second],
            vec![
                json!({
                    "type": "process",
                    "name": "Ambiguous",
                    "inherits": "Shared",
                    "speed": 100
                }),
                json!({ "type": "process", "name": "Shared", "speed": 10 }),
                json!({ "type": "process", "name": "Shared", "speed": 20 }),
            ],
        );
        assert_eq!(
            index.effective_values(index_of(&index, &ambiguous_summary)),
            None
        );
    }

    #[test]
    fn shared_base_resolution_resolves_multiple_children() {
        let entries = vec![
            entry(PresetOrigin::Bundled, "base", "Base", None),
            entry(PresetOrigin::Bundled, "first", "First", Some("Base")),
            entry(PresetOrigin::User, "second", "Second", Some("Base")),
        ];
        let mut records: Vec<PresetRecord> = entries
            .into_iter()
            .map(|entry| PresetRecord {
                summary: entry.summary,
                inherits: entry.inherits,
                selectable: entry.selectable,
                resolution: Resolution::Pending,
                parent: None,
                values: None,
            })
            .collect();
        let mut diagnostics = Vec::new();

        resolve_records(&mut records, &mut diagnostics);

        assert!(diagnostics.is_empty());
        assert!(
            records
                .iter()
                .all(|record| matches!(record.resolution, Resolution::Resolved))
        );
    }

    #[test]
    fn parse_rejects_unsafe_parent_references_without_echoing_them() {
        for unsafe_parent in [
            "/Users/alice/secret/base",
            "https://user:secret@example.invalid/base",
            "..\\Users\\alice\\secret",
            "../secret/base",
        ] {
            let error = parse_preset(
                &json!({
                    "type": "process",
                    "name": "Child",
                    "inherits": unsafe_parent
                })
                .to_string(),
                PresetKind::Process,
                None,
            )
            .expect_err("unsafe parent reference must be rejected");
            let PresetFileError::Invalid(message) = error else {
                panic!("expected invalid preset error");
            };
            assert_eq!(message, "preset inherits must be a safe display name");
            assert!(!message.contains("alice"));
            assert!(!message.contains("secret"));
        }
    }

    #[test]
    fn failure_messages_never_echo_unsafe_parent_references() {
        let failure = ResolveFailure::Missing {
            parent: "/Users/alice/secret/base".to_string(),
        };
        let message = failure.message();
        assert!(!message.contains("/Users/alice/secret/base"));
        assert!(message.contains("invalid reference"));
    }

    #[test]
    fn parse_accepts_safe_parent_reference() {
        let parsed = parse_preset(
            &json!({
                "type": "process",
                "name": "Child",
                "inherits": "Shared Base @Q2"
            })
            .to_string(),
            PresetKind::Process,
            None,
        )
        .expect("safe parent reference");
        assert_eq!(parsed.inherits.as_deref(), Some("Shared Base @Q2"));
    }

    #[test]
    fn effective_values_follow_validated_links_after_entry_sort() {
        let dir = TempRoot::new("sort");
        let first_root = dir.path.join("orca-user-one");
        let second_root = dir.path.join("orca-user-two");
        write_preset(
            &first_root,
            "process/Z Base.json",
            &json!({
                "type": "process",
                "name": "Z Base",
                "from": "User",
                "instantiation": "false",
                "speed": 100,
                "layers": { "count": 1, "base": true }
            }),
        );
        write_preset(
            &first_root,
            "process/B Child.json",
            &json!({
                "type": "process",
                "name": "B Child",
                "from": "User",
                "inherits": "Z Base",
                "speed": 200
            }),
        );
        write_preset(
            &second_root,
            "process/A Child.json",
            &json!({
                "type": "process",
                "name": "A Child",
                "from": "User",
                "inherits": "Z Base",
                "layers": { "pattern": "lines" }
            }),
        );
        let roots = [
            ProfileRoot {
                slicer: Slicer::OrcaSlicer,
                origin: PresetOrigin::User,
                path: first_root,
            },
            ProfileRoot {
                slicer: Slicer::OrcaSlicer,
                origin: PresetOrigin::User,
                path: second_root,
            },
        ];

        let index = PresetIndex::build_with_values(Slicer::OrcaSlicer, &roots);
        assert!(index.diagnostics.is_empty(), "{:?}", index.diagnostics);
        let ids: Vec<&str> = index
            .entries
            .iter()
            .map(|entry| entry.summary.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["process/A Child", "process/B Child", "process/Z Base"]
        );

        let a_summary = index.entries[0].summary.clone();
        assert_eq!(
            index.effective_values(index_of(&index, &a_summary)),
            Some(json!({
                "speed": 100,
                "layers": { "count": 1, "base": true, "pattern": "lines" }
            }))
        );
        let b_summary = index.entries[1].summary.clone();
        assert_eq!(
            index.effective_values(index_of(&index, &b_summary)),
            Some(json!({
                "speed": 200,
                "layers": { "count": 1, "base": true }
            }))
        );
    }

    #[test]
    fn build_without_retention_keeps_objects_empty_and_yields_no_values() {
        let dir = TempRoot::new("retention");
        let root = dir.path.join("orca-user");
        write_preset(
            &root,
            "process/Base.json",
            &json!({
                "type": "process",
                "name": "Base",
                "from": "User",
                "instantiation": "false",
                "speed": 100,
                "keep": "base"
            }),
        );
        write_preset(
            &root,
            "process/Child.json",
            &json!({
                "type": "process",
                "name": "Child",
                "from": "User",
                "inherits": "Base",
                "speed": 200
            }),
        );
        let roots = [ProfileRoot {
            slicer: Slicer::OrcaSlicer,
            origin: PresetOrigin::User,
            path: root,
        }];

        let plain = PresetIndex::build(Slicer::OrcaSlicer, &roots);
        assert!(plain.records.iter().all(|record| record.values.is_none()));
        assert_eq!(plain.entries.len(), 2);
        let child_summary = plain
            .entries
            .iter()
            .find(|entry| entry.summary.name == "Child")
            .expect("child entry")
            .summary
            .clone();
        assert_eq!(
            plain.effective_values(index_of(&plain, &child_summary)),
            None
        );

        let retained = PresetIndex::build_with_values(Slicer::OrcaSlicer, &roots);
        assert!(
            retained
                .records
                .iter()
                .all(|record| record.values.is_some())
        );
        assert_eq!(retained.entries, plain.entries);
        assert_eq!(retained.diagnostics, plain.diagnostics);
        assert_eq!(retained.summaries(), plain.summaries());
        assert_eq!(
            retained.effective_values(index_of(&retained, &child_summary)),
            Some(json!({ "speed": 200, "keep": "base" }))
        );
    }

    #[test]
    fn build_and_build_with_values_differ_by_retained_values() {
        let dir = TempRoot::new("equality");
        let root = dir.path.join("orca-user");
        write_preset(
            &root,
            "process/Base.json",
            &json!({
                "type": "process",
                "name": "Base",
                "from": "User",
                "instantiation": "false",
                "speed": 100
            }),
        );
        write_preset(
            &root,
            "process/Child.json",
            &json!({
                "type": "process",
                "name": "Child",
                "from": "User",
                "inherits": "Base",
                "speed": 200
            }),
        );
        let roots = [ProfileRoot {
            slicer: Slicer::OrcaSlicer,
            origin: PresetOrigin::User,
            path: root,
        }];

        fn assert_eq_trait<T: Eq>(_: &T) {}

        let plain = PresetIndex::build(Slicer::OrcaSlicer, &roots);
        let retained = PresetIndex::build_with_values(Slicer::OrcaSlicer, &roots);
        assert_eq_trait(&plain);
        assert_eq_trait(&retained);
        assert_ne!(plain, retained);
        assert_ne!(retained, plain);
        assert_eq!(plain.entries, retained.entries);
        assert_eq!(plain.diagnostics, retained.diagnostics);
        assert_eq!(plain.candidates, retained.candidates);
        let child = retained
            .candidates
            .iter()
            .find(|candidate| candidate.summary.name == "Child")
            .expect("child candidate");
        assert_eq!(plain.effective_values(child.record_index), None);
        assert_eq!(
            retained.effective_values(child.record_index),
            Some(json!({ "speed": 200 }))
        );
    }

    #[test]
    fn retained_candidates_link_to_records_after_sort_remap() {
        let dir = TempRoot::new("candidate-links");
        let first_root = dir.path.join("orca-user-one");
        let second_root = dir.path.join("orca-user-two");
        write_preset(
            &first_root,
            "process/Z Base.json",
            &json!({
                "type": "process",
                "name": "Z Base",
                "from": "User",
                "instantiation": "false",
                "speed": 100
            }),
        );
        write_preset(
            &first_root,
            "process/B Child.json",
            &json!({
                "type": "process",
                "name": "B Child",
                "from": "User",
                "inherits": "Z Base",
                "speed": 200
            }),
        );
        write_preset(
            &second_root,
            "process/A Child.json",
            &json!({
                "type": "process",
                "name": "A Child",
                "from": "User",
                "inherits": "Z Base",
                "layers": { "pattern": "lines" }
            }),
        );
        let roots = [
            ProfileRoot {
                slicer: Slicer::OrcaSlicer,
                origin: PresetOrigin::User,
                path: first_root,
            },
            ProfileRoot {
                slicer: Slicer::OrcaSlicer,
                origin: PresetOrigin::User,
                path: second_root,
            },
        ];

        let index = PresetIndex::build_with_values(Slicer::OrcaSlicer, &roots);
        let candidate = index
            .candidates
            .iter()
            .find(|candidate| candidate.summary.id == "process/A Child")
            .expect("retained candidate");
        let record_index = candidate.record_index;
        assert_eq!(index.records[record_index].summary.id, "process/A Child");
        assert_eq!(
            index.effective_values(record_index),
            Some(json!({
                "speed": 100,
                "layers": { "pattern": "lines" }
            }))
        );
    }
}
