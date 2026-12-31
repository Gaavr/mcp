//! Shared typed models for status, presets and errors.

use std::fmt;

use serde::{Deserialize, Serialize};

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
