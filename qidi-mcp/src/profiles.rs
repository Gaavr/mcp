//! Offline profile listing shared by the CLI and MCP transports.

use crate::config::ProfileConfig;
use crate::index::SelectorCandidate;
use crate::model::{
    Error, PresetKind, PresetOrigin, PresetSummary, ProfileDiagnostic, ProfileList,
    ProfileSelector, Slicer,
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

/// Resolve one explicit profile selector over configured local roots.
///
/// Every matching selectable preset candidate across all roots is considered,
/// including candidates whose identity is collapsed in the listing index. A
/// selector without an origin accepts either origin. Exactly one candidate
/// must match; zero matches is unknown and multiple matches are ambiguous
/// regardless of origin or root order.
pub fn resolve_profile(
    config: &ProfileConfig,
    env: &RootEnvironment,
    selector: &ProfileSelector,
) -> Result<PresetSummary, Error> {
    let roots = resolve_profile_roots(config, env);
    resolve_profile_from_roots(&roots, selector)
}

/// Resolve one explicit profile selector over already resolved roots.
///
/// Synthetic roots carrying explicit origins may be passed directly. Hidden
/// bases are not selectable and never resolve.
pub fn resolve_profile_from_roots(
    roots: &[ProfileRoot],
    selector: &ProfileSelector,
) -> Result<PresetSummary, Error> {
    let (matched, hidden) = match selector.slicer {
        Slicer::QidiStudio => {
            let index = QidiIndex::build(roots);
            collect_matches(index.selector_candidates(), selector)
        }
        Slicer::OrcaSlicer => {
            let index = OrcaIndex::build(roots);
            collect_matches(index.selector_candidates(), selector)
        }
    };

    let mut matched = matched;
    match matched.len() {
        0 if hidden > 0 => Err(Error::Preset {
            message: "unknown profile selection: hidden base is not selectable".to_string(),
        }),
        0 => Err(Error::Preset {
            message: "unknown profile selection".to_string(),
        }),
        1 => Ok(matched.remove(0)),
        count => Err(Error::Preset {
            message: format!("ambiguous profile selection: {count} matching candidates"),
        }),
    }
}

fn collect_matches(
    candidates: &[SelectorCandidate],
    selector: &ProfileSelector,
) -> (Vec<PresetSummary>, usize) {
    let mut matched = Vec::new();
    let mut hidden = 0;
    for candidate in candidates {
        let summary = &candidate.summary;
        if summary.kind != selector.kind || summary.id != selector.id {
            continue;
        }
        if selector
            .origin
            .is_some_and(|origin| summary.origin != origin)
        {
            continue;
        }
        if candidate.selectable {
            matched.push(summary.clone());
        } else {
            hidden += 1;
        }
    }
    (matched, hidden)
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
