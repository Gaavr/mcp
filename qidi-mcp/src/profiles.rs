//! Offline profile listing shared by the CLI and MCP transports.

use serde_json::Value;

use crate::config::ProfileConfig;
use crate::index::{PresetIndex, SelectorCandidate};
use crate::model::{
    Error, PresetKind, PresetOrigin, PresetSummary, ProfileDiagnostic, ProfileList,
    ProfileSelector, Slicer,
};
use crate::orca::OrcaIndex;
use crate::qidi::QidiIndex;
use crate::roots::{ProfileRoot, RootEnvironment, resolve_profile_roots};

/// A resolved selectable preset with its merged effective values.
///
/// Effective values apply the validated inheritance chain from root base to
/// the selected preset, excluding top-level preset metadata keys. Validation
/// failures yield no resolved preset and no partial values.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectivePreset {
    pub summary: PresetSummary,
    pub values: Value,
}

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
    match selector.slicer {
        Slicer::QidiStudio => {
            let index = QidiIndex::build(roots);
            select_profile(index.selector_candidates(), selector).map(|candidate| candidate.summary)
        }
        Slicer::OrcaSlicer => {
            let index = OrcaIndex::build(roots);
            select_profile(index.selector_candidates(), selector).map(|candidate| candidate.summary)
        }
    }
}

/// Resolve one explicit profile selector and merge its effective values.
///
/// A missing, cyclic, ambiguous or invalid inheritance chain yields a preset
/// error with no merged values and no partial result.
pub fn resolve_effective_preset(
    config: &ProfileConfig,
    env: &RootEnvironment,
    selector: &ProfileSelector,
) -> Result<EffectivePreset, Error> {
    let roots = resolve_profile_roots(config, env);
    resolve_effective_preset_from_roots(&roots, selector)
}

/// Resolve one explicit profile selector over already resolved roots and merge
/// its validated inheritance chain into effective values.
pub fn resolve_effective_preset_from_roots(
    roots: &[ProfileRoot],
    selector: &ProfileSelector,
) -> Result<EffectivePreset, Error> {
    let index = PresetIndex::build_with_values(selector.slicer, roots);
    let candidate = select_profile(index.selector_candidates(), selector)?;
    let values = match index.effective_values(candidate.record_index) {
        Some(values) => values,
        None => {
            let message = index
                .preset_failure(candidate.record_index)
                .expect("a selected candidate without effective values carries a failure");
            return Err(Error::Preset {
                message: message.to_string(),
            });
        }
    };
    Ok(EffectivePreset {
        summary: candidate.summary,
        values,
    })
}

fn select_profile(
    candidates: &[SelectorCandidate],
    selector: &ProfileSelector,
) -> Result<SelectorCandidate, Error> {
    let (mut matched, hidden) = collect_matches(candidates, selector);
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
) -> (Vec<SelectorCandidate>, usize) {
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
            matched.push(candidate.clone());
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
