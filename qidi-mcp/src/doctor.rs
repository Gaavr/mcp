//! Typed models for offline configuration diagnostics.
//!
//! The JSON field contract is fixed: the report has `status` and `sections`,
//! `sections` has `printer` and `profiles`, and each section has `status`,
//! `error_kind` and `message`. Error fields are `null` for an `ok` section.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::ConfigFile;
use crate::model::Error;

/// Overall or per-section diagnostic status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorStatus {
    Ok,
    Error,
}

/// Diagnostic result of one configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoctorSection {
    pub status: DoctorStatus,
    pub error_kind: Option<String>,
    pub message: Option<String>,
}

impl DoctorSection {
    pub fn ok() -> Self {
        Self {
            status: DoctorStatus::Ok,
            error_kind: None,
            message: None,
        }
    }

    pub fn error(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status: DoctorStatus::Error,
            error_kind: Some(kind.into()),
            message: Some(message.into()),
        }
    }

    pub fn is_ok(&self) -> bool {
        self.status == DoctorStatus::Ok
    }
}

/// Independent printer and profiles section results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoctorSections {
    pub printer: DoctorSection,
    pub profiles: DoctorSection,
}

/// Completed offline diagnostic report.
///
/// The overall status is `ok` only when both sections are `ok`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoctorReport {
    pub status: DoctorStatus,
    pub sections: DoctorSections,
}

impl DoctorReport {
    pub fn new(printer: DoctorSection, profiles: DoctorSection) -> Self {
        let status = if printer.is_ok() && profiles.is_ok() {
            DoctorStatus::Ok
        } else {
            DoctorStatus::Error
        };
        Self {
            status,
            sections: DoctorSections { printer, profiles },
        }
    }

    pub fn is_ok(&self) -> bool {
        self.status == DoctorStatus::Ok
    }
}

/// Run offline configuration diagnostics for one configuration path.
///
/// The file is loaded once through [`ConfigFile::load`], so the printer and
/// profiles sections are reported independently. Only existing error kinds and
/// privacy-safe messages are copied into the report.
pub fn diagnose(config_path: impl Into<PathBuf>) -> DoctorReport {
    let loaded = ConfigFile::new(config_path).load();
    DoctorReport::new(
        section_from_result(loaded.printer),
        section_from_result(loaded.profiles),
    )
}

fn section_from_result<T>(result: Result<T, Error>) -> DoctorSection {
    match result {
        Ok(_) => DoctorSection::ok(),
        Err(error) => DoctorSection::error(error.kind(), error.message()),
    }
}
