//! Shared typed models for status, presets and errors.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Printer readiness reported independently from measurements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Readiness {
    Ready,
    Starting,
    Disconnected,
    Unknown,
}

/// Typed printer status.
///
/// Missing or unavailable measurements are represented as `None` and kept in
/// JSON as `null` instead of being dropped. Zero is a real measurement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrinterStatus {
    pub readiness: Readiness,
    #[serde(default)]
    pub progress: Option<f64>,
    #[serde(default)]
    pub nozzle_temperature: Option<f64>,
    #[serde(default)]
    pub bed_temperature: Option<f64>,
    #[serde(default)]
    pub chamber_temperature: Option<f64>,
}

/// Supported slicer applications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slicer {
    QidiStudio,
    OrcaSlicer,
}

/// Supported preset categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetKind {
    Machine,
    Process,
    Filament,
}

/// Where a preset was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetOrigin {
    Bundled,
    User,
}

/// Display summary of one local preset.
///
/// The identity is keyed by slicer, kind, origin and relative identity so
/// entries with the same display name remain distinct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetSummary {
    pub slicer: Slicer,
    pub kind: PresetKind,
    pub origin: PresetOrigin,
    pub id: String,
    pub name: String,
}

/// An indexing problem isolated to one source or preset entry.
///
/// Identities are relative to the profile root and never include absolute
/// paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileDiagnostic {
    pub slicer: Slicer,
    pub origin: PresetOrigin,
    pub kind: Option<PresetKind>,
    pub id: String,
    pub message: String,
}

/// Offline profile listing for both supported slicers.
///
/// Presets and diagnostics are in stable order and retain slicer identity for
/// entries that share a display name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileList {
    pub presets: Vec<PresetSummary>,
    pub diagnostics: Vec<ProfileDiagnostic>,
}

/// Explicit selector for one side of an offline profile comparison.
///
/// A selector without an origin matches presets of either origin; an explicit
/// origin restricts matching to that origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileSelector {
    pub slicer: Slicer,
    pub kind: PresetKind,
    #[serde(default)]
    pub origin: Option<PresetOrigin>,
    pub id: String,
}

/// Typed request for comparing two explicitly selected presets.
///
/// The request carries only selectors. Profile roots and other locations come
/// from the local configuration file, never from protocol input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonRequest {
    pub left: ProfileSelector,
    pub right: ProfileSelector,
}

/// Typed request for inspecting one explicitly selected preset.
///
/// The request carries only an existing `ProfileSelector`. Profile roots and
/// other locations come from the local configuration file, never from
/// protocol input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectionRequest {
    pub selector: ProfileSelector,
}

/// Display reference for a selected preset in a comparison result.
///
/// The identity is relative to the profile root and never contains an
/// absolute path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetReference {
    pub slicer: Slicer,
    pub kind: PresetKind,
    pub origin: PresetOrigin,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub slicer_version: Option<String>,
}

/// Result of inspecting one resolved local preset.
///
/// The result reuses `PresetReference` for the selected preset and carries
/// only validated allowlisted parameters in deterministic sorted key order.
/// Raw effective values and unlisted keys are never exposed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InspectionResult {
    pub preset: PresetReference,
    pub parameters: BTreeMap<String, Value>,
}

/// State of one side of a changed key.
///
/// Missing keys, null values and empty strings or arrays remain distinct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DifferenceState {
    Missing,
    Null,
    EmptyString,
    EmptyArray,
    Value,
}

/// One side of a changed key.
///
/// `value` carries the JSON value when `state` is `value` and is `null`
/// otherwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DifferenceSide {
    pub state: DifferenceState,
    #[serde(default)]
    pub value: Value,
}

/// One changed key with its path and both typed sides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DifferenceEntry {
    pub path: Vec<String>,
    pub left: DifferenceSide,
    pub right: DifferenceSide,
}

/// Counts for a completed comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparisonSummary {
    pub difference_count: usize,
}

/// Diagnostic emitted by a profile comparison.
///
/// Diagnostics identify presets by relative identity and display metadata and
/// never contain absolute paths or raw profile contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparisonDiagnostic {
    pub slicer: Slicer,
    pub origin: PresetOrigin,
    pub kind: PresetKind,
    pub id: String,
    pub message: String,
}

/// Result of comparing two resolved local presets.
///
/// Unchanged values and raw configurations are omitted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComparisonResult {
    pub left: PresetReference,
    pub right: PresetReference,
    pub differences: Vec<DifferenceEntry>,
    pub summary: ComparisonSummary,
    pub diagnostics: Vec<ComparisonDiagnostic>,
}

/// Typed error model shared by services and transports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Error {
    InvalidPrinterConfig { message: String },
    InvalidProfileConfig { message: String },
    ConfigRead { message: String },
    Connection { message: String },
    Authentication { message: String },
    Timeout { message: String },
    InvalidResponse { message: String },
    Preset { message: String },
    Internal { message: String },
}

impl Error {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidPrinterConfig { .. } => "invalid_printer_config",
            Self::InvalidProfileConfig { .. } => "invalid_profile_config",
            Self::ConfigRead { .. } => "config_read",
            Self::Connection { .. } => "connection",
            Self::Authentication { .. } => "authentication",
            Self::Timeout { .. } => "timeout",
            Self::InvalidResponse { .. } => "invalid_response",
            Self::Preset { .. } => "preset",
            Self::Internal { .. } => "internal",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::InvalidPrinterConfig { message }
            | Self::InvalidProfileConfig { message }
            | Self::ConfigRead { message }
            | Self::Connection { message }
            | Self::Authentication { message }
            | Self::Timeout { message }
            | Self::InvalidResponse { message }
            | Self::Preset { message }
            | Self::Internal { message } => message,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Error {}
