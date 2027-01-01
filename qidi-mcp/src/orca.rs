//! Offline index of OrcaSlicer bundled and user presets.
//!
//! OrcaSlicer bundled roots use the vendor index layout: top-level JSON files
//! list presets by kind with paths relative to the vendor directory. User roots
//! use `machine`, `process` and `filament` directories directly under the root.
//!
//! Indexed entries are keyed by slicer, kind, origin and a relative identity.
//! Invalid or missing sources are reported per entry as diagnostics that never
//! include absolute paths.

use crate::index::PresetIndex;
use crate::model::{PresetSummary, Slicer};
use crate::roots::ProfileRoot;

/// One indexed OrcaSlicer preset with its resolved inheritance status.
pub type OrcaPreset = crate::index::IndexEntry;

/// An indexing problem isolated to one source or preset entry.
///
/// Identities are relative to the profile root and never include absolute
/// paths.
pub type OrcaDiagnostic = crate::index::IndexDiagnostic;

/// Index of local OrcaSlicer presets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OrcaIndex {
    inner: PresetIndex,
}

impl OrcaIndex {
    /// Index all existing OrcaSlicer roots in `roots`.
    ///
    /// Roots for other slicers are ignored. Errors in one vendor index, user
    /// file or preset entry are isolated and do not prevent valid entries from
    /// being indexed.
    pub fn build(roots: &[ProfileRoot]) -> Self {
        Self {
            inner: PresetIndex::build(Slicer::OrcaSlicer, roots),
        }
    }

    /// Every indexed preset, including hidden bases.
    pub fn entries(&self) -> &[OrcaPreset] {
        self.inner.entries()
    }

    /// Isolated indexing diagnostics in stable order.
    pub fn diagnostics(&self) -> &[OrcaDiagnostic] {
        self.inner.diagnostics()
    }

    /// Display summaries for selectable presets in stable order.
    pub fn summaries(&self) -> Vec<PresetSummary> {
        self.inner.summaries()
    }

    /// Every parsed preset candidate, including duplicate identities.
    pub(crate) fn selector_candidates(&self) -> &[crate::index::SelectorCandidate] {
        self.inner.selector_candidates()
    }
}
