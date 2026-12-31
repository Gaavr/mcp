//! Offline profile listing shared by the CLI and MCP transports.

use crate::config::ProfileConfig;
use crate::model::{
    PresetKind, PresetOrigin, PresetSummary, ProfileDiagnostic, ProfileList, Slicer,
};
use crate::orca::OrcaIndex;
use crate::qidi::QidiIndex;
use crate::roots::{ProfileRoot, RootEnvironment, resolve_profile_roots};

/// Index local presets for both slicers without network access.
///
/// Presets and diagnostics are ordered by slicer, kind, origin and relative
/// identity. Duplicate display names across slicers remain separate entries.
pub fn list_profiles(config: &ProfileConfig, env: &RootEnvironment) -> ProfileList {
    let roots = resolve_profile_roots(config, env);
    list_profiles_from_roots(&roots)
}

/// Index presets from already resolved roots without network access.
pub fn list_profiles_from_roots(roots: &[ProfileRoot]) -> ProfileList {
    let qidi = QidiIndex::build(roots);
    let orca = OrcaIndex::build(roots);

    let mut presets: Vec<PresetSummary> = qidi
        .summaries()
        .into_iter()
        .chain(orca.summaries())
        .collect();
    presets.sort_by(|left, right| {
        (
            slicer_rank(left.slicer),
            kind_rank(left.kind),
            origin_rank(left.origin),
            left.id.as_str(),
            left.name.as_str(),
        )
            .cmp(&(
                slicer_rank(right.slicer),
                kind_rank(right.kind),
                origin_rank(right.origin),
                right.id.as_str(),
                right.name.as_str(),
            ))
    });

    let mut diagnostics: Vec<ProfileDiagnostic> = qidi
        .diagnostics()
        .iter()
        .map(|diagnostic| ProfileDiagnostic {
            slicer: Slicer::QidiStudio,
            origin: diagnostic.origin,
            kind: diagnostic.kind,
            id: diagnostic.id.clone(),
            message: diagnostic.message.clone(),
        })
        .chain(
            orca.diagnostics()
                .iter()
                .map(|diagnostic| ProfileDiagnostic {
                    slicer: Slicer::OrcaSlicer,
                    origin: diagnostic.origin,
                    kind: diagnostic.kind,
                    id: diagnostic.id.clone(),
                    message: diagnostic.message.clone(),
                }),
        )
        .collect();
    diagnostics.sort_by(|left, right| {
        (
            slicer_rank(left.slicer),
            origin_rank(left.origin),
            left.kind.map(kind_rank).unwrap_or(0),
            left.id.as_str(),
            left.message.as_str(),
        )
            .cmp(&(
                slicer_rank(right.slicer),
                origin_rank(right.origin),
                right.kind.map(kind_rank).unwrap_or(0),
                right.id.as_str(),
                right.message.as_str(),
            ))
    });

    ProfileList {
        presets,
        diagnostics,
    }
}

fn slicer_rank(slicer: Slicer) -> u8 {
    match slicer {
        Slicer::QidiStudio => 0,
        Slicer::OrcaSlicer => 1,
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
