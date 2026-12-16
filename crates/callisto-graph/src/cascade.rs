use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use callisto_model::{
    BumpReason, ConfigKey, Coverage, DepEdge, DepKind, DepLocator, DepSpec, Diagnostic, DiagnosticCode,
    DiagnosticSeverity, Ecosystem, GrammarMismatch, PackageId, Severity, Version,
};

use crate::config::GroupTable;
use crate::config::{CascadeConfig, CascadeMode};
use crate::error::GraphError;
use crate::identity::IdentityIndex;
use crate::resolver::DependencyResolver;
use crate::tags::TagIndex;

mod converged;
pub use converged::{ConvergedTarget, ConvergedTargets};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CascadeDecision {
    pub severity: Severity,
    pub rewrite: bool,
    pub governed_by: Option<ConfigKey>,
    pub escalated: bool,
    pub unknown_coverage: bool,
}

pub fn cascade_action(kind: DepKind, coverage: Coverage, source: Severity, cfg: &CascadeConfig) -> CascadeDecision {
    use Coverage::*;
    use DepKind::*;

    let effective = match (cfg.mode, coverage) {
        (CascadeMode::Always, _) => DoesNotCover,
        (CascadeMode::OutOfRange, Covers) => Covers,
        (CascadeMode::OutOfRange, DoesNotCover) => DoesNotCover,
        (CascadeMode::OutOfRange, Unknown) => Covers,
    };

    let rewrite = matches!(coverage, DoesNotCover);

    let (severity, governed_by, escalated) = match (kind, effective) {
        (Runtime | Optional | Build, Covers) => (Severity::None, None, false),
        (Runtime | Optional | Build, DoesNotCover) => (
            cfg.bump_severity.as_severity(),
            Some(ConfigKey::CASCADE_BUMP_SEVERITY),
            false,
        ),
        (Peer, Covers) => (Severity::None, None, false),
        (Peer, DoesNotCover)
            if cfg.peer_escalation
                && matches!(coverage, DoesNotCover)
                && matches!(source, Severity::Minor | Severity::Major) =>
        {
            (Severity::Major, Some(ConfigKey::CASCADE_PEER_ESCALATION), true)
        }
        (Peer, DoesNotCover) => (
            cfg.bump_severity.as_severity(),
            Some(ConfigKey::CASCADE_BUMP_SEVERITY),
            false,
        ),
        _ => (Severity::None, None, false),
    };

    let governed_by = match (cfg.mode, coverage, severity) {
        (CascadeMode::Always, Covers | Unknown, s) if s != Severity::None => Some(ConfigKey::CASCADE_MODE),
        _ => governed_by,
    };

    CascadeDecision {
        severity,
        rewrite,
        governed_by,
        escalated,
        unknown_coverage: matches!(coverage, Unknown),
    }
}

pub fn coverage(spec: &DepSpec, new: &Version) -> Result<Coverage, GrammarMismatch> {
    match spec {
        DepSpec::Exact(v) => {
            if v == new {
                Ok(Coverage::Covers)
            } else {
                Ok(Coverage::DoesNotCover)
            }
        }
        DepSpec::CargoBare(v) => {
            if caret_covers(v, new)? {
                Ok(Coverage::Covers)
            } else {
                Ok(Coverage::DoesNotCover)
            }
        }
        DepSpec::Range(req, _) => {
            if req.matches(new)? {
                Ok(Coverage::Covers)
            } else {
                Ok(Coverage::DoesNotCover)
            }
        }
        DepSpec::Workspace(_) => Ok(Coverage::Covers),
        DepSpec::WorkspaceProtocol(workspace) => workspace.coverage(new),
        DepSpec::Catalog(_) | DepSpec::Opaque(_) => Ok(Coverage::Unknown),
    }
}

/// The spec as the dependent last published it, with a `workspace:` shorthand resolved against the current version.
fn published_spec<'a>(edge: &'a DepEdge, base: &BTreeMap<PackageId, Version>) -> Cow<'a, DepSpec> {
    match (&edge.spec, base.get(&edge.to)) {
        (DepSpec::WorkspaceProtocol(workspace), Some(current)) => {
            Cow::Owned(DepSpec::WorkspaceProtocol(workspace.published(current)))
        }
        _ => Cow::Borrowed(&edge.spec),
    }
}

pub(crate) fn caret_covers(cur: &Version, new: &Version) -> Result<bool, GrammarMismatch> {
    let cmp = Version::compare(new, cur)?;
    if cmp.is_lt() {
        return Ok(false);
    }
    // A caret requirement always matches the version it names, pre-release or not.
    if new == cur {
        return Ok(true);
    }
    // A pre-release is never covered by a caret range (^1.2.3 does not cover 1.9.0-alpha.1).
    if new.is_prerelease() {
        return Ok(false);
    }
    let cur_maj = cur.major().unwrap_or(0);
    let cur_min = cur.minor().unwrap_or(0);
    let new_maj = new.major().unwrap_or(0);
    let new_min = new.minor().unwrap_or(0);

    if cur_maj > 0 {
        Ok(new_maj == cur_maj)
    } else if cur_min > 0 {
        Ok(new_maj == 0 && new_min == cur_min)
    } else {
        Ok(new == cur)
    }
}

pub struct CascadeInput<'a, D: DependencyResolver> {
    pub graph: &'a D,
    pub groups: &'a GroupTable,
    pub cfg: &'a CascadeConfig,
    pub seed: &'a BTreeMap<PackageId, Severity>,
    pub reasons: &'a BTreeMap<PackageId, BumpReason>,
    pub base: &'a BTreeMap<PackageId, Version>,
    pub pre: Option<&'a callisto_model::format::PreState>,
    pub tags: &'a TagIndex,
    pub identity: &'a IdentityIndex,
}

#[derive(Clone, Debug, Default)]
pub struct CascadeOutcome {
    pub severities: BTreeMap<PackageId, Severity>,
    pub targets: ConvergedTargets,
    pub reasons: BTreeMap<PackageId, BumpReason>,
    pub governed_by: BTreeMap<PackageId, ConfigKey>,
    pub rewrites: BTreeMap<RewriteKey, SpecRewrite>,
    /// Per consumer, the bumped dependencies it was updated for; the changelog's "Dependency updates" list.
    pub dependency_updates: BTreeMap<PackageId, BTreeMap<PackageId, DepKind>>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn run_cascade<D: DependencyResolver>(input: CascadeInput<'_, D>) -> Result<CascadeOutcome, GraphError> {
    solve_cascade(input)
}

pub(crate) fn manifest_ecosystem(from_manifest: &std::path::Path) -> Ecosystem {
    callisto_model::ManifestFormat::from_path(from_manifest)
        .map(|fmt| fmt.ecosystem())
        .unwrap_or(Ecosystem::Npm)
}

pub(crate) fn dependency_rewrite_key(edge: &DepEdge) -> RewriteKey {
    RewriteKey {
        target: if edge.inherited {
            DepWriteTarget::CargoWorkspaceDependency {
                root_manifest: edge.from_manifest.clone(),
            }
        } else {
            DepWriteTarget::Manifest(edge.from_manifest.clone())
        },
        name: edge.name.clone(),
        kind: if edge.inherited { None } else { Some(edge.kind) },
        // An inherited declaration is rewritten once, in the workspace root, whichever member table names it.
        locator: if edge.inherited {
            DepLocator::default()
        } else {
            edge.locator.clone()
        },
    }
}

/// Propagates `input.seed`'s severities outward to dependents until no
/// target version changes, or `convergence_bound`'s iteration cap is
/// exceeded ([`GraphError::CascadeNotConverged`]) -- turns a would-be
/// infinite loop into a reportable bug, bound derived from package count.
///
/// One pass: pop a package, compute its bumped target, walk every
/// dependent edge, apply [`cascade_action`] to decide if that dependent's
/// severity/target changes and gets re-queued.
///
/// A genuine cross-grammar coverage failure (`coverage`'s `Err`, e.g.
/// SemVer target vs. PEP440 spec) aborts the whole cascade with
/// `Err(GraphError::GrammarMismatch)`. Soft instead: `Catalog`/`Opaque`
/// specs never have coverage tested (`coverage` returns `Unknown`
/// unconditionally), so they can't block anything -- `Catalog` gets
/// [`DiagnosticCode::CatalogSpecNotRewritten`], `Opaque` gets no
/// diagnostic. [`DiagnosticCode::RangeNotRoundTrippable`]'s real trigger
/// is a different step: `rewrite_spec`, when a mechanical range rewrite
/// (not a coverage test) fails on an otherwise-known-coverage spec.
pub fn solve_cascade<D: DependencyResolver>(input: CascadeInput<'_, D>) -> Result<CascadeOutcome, GraphError> {
    let mut out = CascadeOutcome {
        severities: input.seed.clone(),
        reasons: input.reasons.clone(),
        ..Default::default()
    };

    // Provisional: the loop below may still move them, so nothing here may rewrite a range from them.
    let mut targets: BTreeMap<PackageId, Version> = BTreeMap::new();
    for (id, &sev) in input.seed {
        let t = bump_target(id, sev, &input)?;
        targets.insert(id.clone(), t);
    }

    let mut worklist: BTreeSet<PackageId> = targets.keys().cloned().collect();
    let mut iterations = 0;
    let bound = convergence_bound(input.graph.packages().count());
    // Edges already run through rewrite_spec, so the floor-raise pass below doesn't re-diagnose them.
    let mut rewrite_attempted: BTreeSet<RewriteKey> = BTreeSet::new();

    let mut changed = true;
    while changed {
        changed = false;

        while let Some(pkg) = worklist.pop_first() {
            iterations += 1;
            if iterations > bound {
                return Err(GraphError::CascadeNotConverged { iterations });
            }

            let new_version = targets[&pkg].clone();
            let src_sev = out.severities[&pkg];

            let dependents: Vec<DepEdge> = input.graph.dependents_of(&pkg).cloned().collect();
            for edge in dependents {
                let cov = coverage(&published_spec(&edge, input.base), &new_version).map_err(|source| {
                    GraphError::GrammarMismatch {
                        from: edge.from.clone(),
                        to: edge.to.clone(),
                        source,
                    }
                })?;

                let d = cascade_action(edge.kind, cov, src_sev, input.cfg);

                if d.unknown_coverage && !matches!(edge.spec, DepSpec::Opaque(_)) {
                    let code = match edge.spec {
                        DepSpec::Catalog(_) => DiagnosticCode::CatalogSpecNotRewritten,
                        _ => DiagnosticCode::RangeNotRoundTrippable,
                    };
                    out.diagnostics.push(Diagnostic {
                        code,
                        severity: DiagnosticSeverity::Warning,
                        message: format!(
                            "spec `{}` for `{}` could not be tested for coverage",
                            edge.spec.render(),
                            edge.to.display_name()
                        ),
                        package: Some(edge.from.clone()),
                        path: Some(edge.from_manifest.clone()),
                        governed_by: Some(ConfigKey::CASCADE_PRESERVE_NPM_RANGES),
                        escalated_by: None,
                    });
                }

                let cur_sev = out.severities.get(&edge.from).copied().unwrap_or(Severity::None);
                if d.severity > cur_sev {
                    raise(
                        &edge.from,
                        d.severity,
                        &d,
                        &pkg,
                        &edge,
                        &new_version,
                        &mut out,
                        &mut targets,
                        input.groups,
                        &mut worklist,
                        &input,
                    )?;
                }
            }
        }

        // Linked group release severity propagation
        for g in input.groups.linked.values() {
            let max_sev = g.max_severity(&out.severities);
            if max_sev == Severity::None {
                continue;
            }

            // Skip members absent from `input.base`: `bump_target` would hit `MissingField`.
            let mut live_members = Vec::new();
            for id in g.package_members() {
                if !input.base.contains_key(id) {
                    out.diagnostics.push(Diagnostic {
                        code: DiagnosticCode::UnknownPackage,
                        severity: DiagnosticSeverity::Warning,
                        message: format!(
                            "Linked group `{}` references package `{}` which is not in the \
                             workspace; the stale group member is skipped. Remove it from \
                             callisto.toml to silence this warning.",
                            g.name,
                            id.display_name()
                        ),
                        package: Some(id.clone()),
                        path: None,
                        governed_by: Some(ConfigKey::LINKED_GROUP),
                        escalated_by: None,
                    });
                    continue;
                }
                live_members.push(id.clone());
                let cur_sev = out.severities.get(id).copied().unwrap_or(Severity::None);
                if max_sev > cur_sev {
                    out.severities.insert(id.clone(), max_sev);
                }
            }

            let mut winner: Option<Version> = None;
            for id in &live_members {
                let candidate = bump_target(id, max_sev, &input)?;
                winner = Some(match winner {
                    None => candidate,
                    Some(best) => {
                        let cmp = Version::compare(&candidate, &best).map_err(|_grammar_mismatch| {
                            GraphError::GroupGrammarMismatch {
                                group: g.name.clone(),
                                members: live_members
                                    .iter()
                                    .filter_map(|m| targets.get(m).map(|v| (m.clone(), v.clone())))
                                    .collect(),
                            }
                        })?;
                        if cmp.is_gt() {
                            candidate
                        } else {
                            best
                        }
                    }
                });
            }
            let Some(winner) = winner else { continue };

            for id in live_members {
                if targets.get(&id) != Some(&winner) {
                    targets.insert(id.clone(), winner.clone());
                    out.reasons
                        .insert(id.clone(), BumpReason::LinkedGroupUnion { group: g.name.clone() });
                    worklist.insert(id.clone());
                    changed = true;
                }
            }
        }

        // Fixed groups converge on `fixed_group_target`, not the max of per-member candidates.
        for g in input.groups.fixed.values() {
            let max_sev = g.max_severity(&out.severities);
            if max_sev == Severity::None {
                continue;
            }

            // Skip members absent from `input.base`: they would reach `out.severities` and panic in `plan_version`.
            let mut live_members = Vec::new();
            for id in g.package_members() {
                if !input.base.contains_key(id) {
                    out.diagnostics.push(Diagnostic {
                        code: DiagnosticCode::UnknownPackage,
                        severity: DiagnosticSeverity::Warning,
                        message: format!(
                            "Fixed group `{}` references package `{}` which is not in the \
                             workspace; the stale group member is skipped. Remove it from \
                             callisto.toml to silence this warning.",
                            g.name,
                            id.display_name()
                        ),
                        package: Some(id.clone()),
                        path: None,
                        governed_by: Some(ConfigKey::FIXED_GROUP),
                        escalated_by: None,
                    });
                    continue;
                }
                live_members.push(id.clone());
                let cur_sev = out.severities.get(id).copied().unwrap_or(Severity::None);
                if max_sev > cur_sev {
                    out.severities.insert(id.clone(), max_sev);
                }
            }

            let winner =
                crate::groups::fixed_group_target(&g.name, &live_members, input.base, max_sev, input.tags, input.pre)?;

            for id in live_members {
                if targets.get(&id) != Some(&winner) {
                    targets.insert(id.clone(), winner.clone());
                    out.reasons
                        .insert(id.clone(), BumpReason::FixedGroupUnion { group: g.name.clone() });
                    worklist.insert(id.clone());
                    changed = true;
                }
            }
        }
    }

    out.targets = ConvergedTargets::settle(targets);

    // A fixed group can realign `via` after the step that recorded the reason, so name the version that is released.
    for reason in out.reasons.values_mut() {
        if let BumpReason::Cascade { via, dependency_to, .. } = reason
            && let Some(settled) = out.targets.get(via)
        {
            *dependency_to = settled.version().clone();
        }
    }

    // Group alignment can move a target after the worklist first visited it, so rewrites and rejections are derived
    // from the converged targets only.
    for (pkg, new_version) in out.targets.iter() {
        let src_sev = out.severities[pkg];
        for edge in input.graph.dependents_of(pkg) {
            let covers = |spec: &DepSpec| {
                coverage(spec, new_version.version()).map_err(|source| GraphError::GrammarMismatch {
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                    source,
                })
            };
            let d = cascade_action(
                edge.kind,
                covers(&published_spec(edge, input.base))?,
                src_sev,
                input.cfg,
            );

            if d.rewrite || d.severity > Severity::None {
                out.dependency_updates
                    .entry(edge.from.clone())
                    .or_default()
                    .insert(edge.to.clone(), edge.kind);
            }

            // pnpm resolves a `workspace:` shorthand at publish, so only a written range is rewritten.
            if covers(&edge.spec)? == Coverage::DoesNotCover {
                match rewrite_edge(edge, new_version, input.cfg)? {
                    RewriteOutcome::Rewritten(to_spec) => {
                        let key = dependency_rewrite_key(edge);
                        rewrite_attempted.insert(key.clone());
                        out.rewrites.insert(
                            key.clone(),
                            SpecRewrite {
                                key,
                                dependency: edge.to.clone(),
                                from: edge.spec.clone(),
                                to: to_spec,
                            },
                        );
                    }
                    RewriteOutcome::LeftAlone(dg) => {
                        rewrite_attempted.insert(dependency_rewrite_key(edge));
                        out.diagnostics.push(dg);
                    }
                }
            }
        }
    }

    // A releasing package's floor on a co-released dependency is always raised, even when the old spec still covers it.
    for pkg in out.severities.keys().cloned().collect::<Vec<_>>() {
        let deps: Vec<DepEdge> = input.graph.dependencies_of(&pkg).cloned().collect();
        for edge in deps {
            if edge.kind == DepKind::Dev {
                continue;
            }
            if matches!(
                edge.spec,
                DepSpec::Workspace(_) | DepSpec::Catalog(_) | DepSpec::Opaque(_)
            ) {
                continue;
            }
            let Some(new_version) = out.targets.get(&edge.to) else {
                continue;
            };
            if matches!(edge.spec, DepSpec::WorkspaceProtocol(_))
                && coverage(&edge.spec, new_version.version()).map_err(|source| GraphError::GrammarMismatch {
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                    source,
                })? != Coverage::DoesNotCover
            {
                continue;
            }

            let key = dependency_rewrite_key(&edge);
            if rewrite_attempted.contains(&key) {
                continue;
            }

            // A floor that cannot be raised (`*`, a bare Python requirement, `||` sets) is harmless while it covers.
            if matches!(coverage(&edge.spec, new_version.version()), Ok(Coverage::Covers))
                && matches!(
                    rewrite_spec(
                        &edge.spec,
                        new_version,
                        manifest_ecosystem(&edge.from_manifest),
                        input.cfg
                    ),
                    RewriteOutcome::LeftAlone(_)
                )
            {
                continue;
            }

            match rewrite_edge(&edge, new_version, input.cfg)? {
                RewriteOutcome::Rewritten(to_spec) => {
                    out.rewrites.entry(key.clone()).or_insert_with(|| SpecRewrite {
                        key,
                        dependency: edge.to.clone(),
                        from: edge.spec.clone(),
                        to: to_spec,
                    });
                }
                RewriteOutcome::LeftAlone(dg) => {
                    out.diagnostics.push(dg);
                }
            }
        }
    }

    Ok(out)
}

fn bump_target<D: DependencyResolver>(
    id: &PackageId,
    sev: Severity,
    input: &CascadeInput<'_, D>,
) -> Result<Version, GraphError> {
    // A fixed-group member's own bump is never visible: its target is always the group's aligned version.
    if let Some(group) = input.groups.fixed_group_of(id) {
        let live: Vec<PackageId> = group
            .package_members()
            .filter(|member| input.base.contains_key(*member))
            .cloned()
            .collect();
        if !live.is_empty() {
            return crate::groups::fixed_group_target(&group.name, &live, input.base, sev, input.tags, input.pre);
        }
    }

    let base = input.base.get(id).cloned().ok_or_else(|| {
        GraphError::Manifest(callisto_model::ManifestError::MissingField {
            path: PathBuf::from(id.name()),
            field: "version",
        })
    })?;

    // PreMode::Exit falls through to a plain `versioning.bump`, which strips a matching pre-release tag directly.
    crate::groups::versioned_bump(id, &base, sev, input.pre)
}

#[allow(clippy::too_many_arguments)]
fn raise<D: DependencyResolver>(
    pkg: &PackageId,
    sev: Severity,
    decision: &CascadeDecision,
    via: &PackageId,
    edge: &DepEdge,
    dependency_to: &Version,
    out: &mut CascadeOutcome,
    targets: &mut BTreeMap<PackageId, Version>,
    groups: &GroupTable,
    worklist: &mut BTreeSet<PackageId>,
    input: &CascadeInput<'_, D>,
) -> Result<bool, GraphError> {
    let cur_sev = out.severities.get(pkg).copied().unwrap_or(Severity::None);
    if sev <= cur_sev {
        return Ok(false);
    }

    out.severities.insert(pkg.clone(), sev);

    let new_reason = if decision.escalated {
        BumpReason::PeerEscalation {
            via: via.clone(),
            spec: edge.spec.render(),
        }
    } else {
        BumpReason::Cascade {
            via: via.clone(),
            dep_kind: edge.kind,
            spec: edge.spec.render(),
            dependency_to: dependency_to.clone(),
        }
    };
    out.reasons.insert(pkg.clone(), new_reason);

    if let Some(ref gov) = decision.governed_by {
        out.governed_by.insert(pkg.clone(), gov.clone());
    }

    let new_t = bump_target(pkg, sev, input)?;
    targets.insert(pkg.clone(), new_t);
    worklist.insert(pkg.clone());

    for sib in groups.fixed_siblings(pkg) {
        let sib_sev = out.severities.get(sib).copied().unwrap_or(Severity::None);
        if sev > sib_sev {
            out.severities.insert(sib.clone(), sev);
            out.reasons.insert(
                sib.clone(),
                BumpReason::FixedGroupUnion {
                    group: groups
                        .fixed_group_of(pkg)
                        .expect("a fixed-group sibling implies the package has a fixed group")
                        .name
                        .clone(),
                },
            );
            let sib_t = bump_target(sib, sev, input)?;
            targets.insert(sib.clone(), sib_t);
            worklist.insert(sib.clone());
        }
    }

    Ok(true)
}

/// Each dependency range that excludes its package's snapshot version, rewritten; a snapshot has no cascade or groups.
pub(crate) fn snapshot_rewrites<D: DependencyResolver>(
    graph: &D,
    versions: BTreeMap<PackageId, Version>,
    cfg: &CascadeConfig,
) -> Result<(Vec<SpecRewrite>, Vec<Diagnostic>), GraphError> {
    let settled = ConvergedTargets::settle(versions);
    let mut rewrites: BTreeMap<RewriteKey, SpecRewrite> = BTreeMap::new();
    let mut diagnostics = Vec::new();

    for pkg in graph.packages() {
        for edge in graph.dependencies_of(&pkg.id) {
            if matches!(edge.spec, DepSpec::Workspace(_) | DepSpec::Catalog(_)) {
                if matches!(edge.spec, DepSpec::Catalog(_)) {
                    diagnostics.push(Diagnostic {
                        code: DiagnosticCode::CatalogSpecNotRewritten,
                        severity: DiagnosticSeverity::Warning,
                        message: format!(
                            "spec `{}` for `{}` could not be tested for coverage",
                            edge.spec.render(),
                            edge.to.display_name()
                        ),
                        package: Some(edge.from.clone()),
                        path: Some(edge.from_manifest.clone()),
                        governed_by: Some(ConfigKey::CASCADE_PRESERVE_NPM_RANGES),
                        escalated_by: None,
                    });
                }
                continue;
            }
            if matches!(edge.spec, DepSpec::Opaque(_)) {
                continue;
            }
            let Some(snap_to) = settled.get(&edge.to) else {
                continue;
            };
            // A spec in another grammar than the snapshot version surfaces as a GrammarMismatch, not silently.
            let covers = coverage(&edge.spec, snap_to.version()).map_err(|source| GraphError::GrammarMismatch {
                from: edge.from.clone(),
                to: edge.to.clone(),
                source,
            })?;
            if matches!(covers, Coverage::Covers) {
                continue;
            }

            match rewrite_edge(edge, snap_to, cfg)? {
                RewriteOutcome::Rewritten(to_spec) => {
                    let key = dependency_rewrite_key(edge);
                    rewrites.entry(key.clone()).or_insert_with(|| SpecRewrite {
                        key,
                        dependency: edge.to.clone(),
                        from: edge.spec.clone(),
                        to: to_spec,
                    });
                }
                RewriteOutcome::LeftAlone(dg) => {
                    diagnostics.push(dg);
                }
            }
        }
    }
    Ok((rewrites.into_values().collect(), diagnostics))
}

pub(crate) fn convergence_bound(package_count: usize) -> usize {
    4 * package_count + 1
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DepWriteTarget {
    Manifest(PathBuf),
    CargoWorkspaceDependency { root_manifest: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RewriteKey {
    pub target: DepWriteTarget,
    pub name: String,
    pub kind: Option<DepKind>,
    pub locator: DepLocator,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpecRewrite {
    pub key: RewriteKey,
    pub dependency: PackageId,
    pub from: DepSpec,
    pub to: DepSpec,
}

pub enum RewriteOutcome {
    Rewritten(DepSpec),
    LeftAlone(Diagnostic),
}

/// Rewrites one dependency edge toward `new`. A range a consumer's published manifest would keep excluding `new`
/// stops the run; only a dev dependency, which consumers never install, is left alone with a warning.
pub(crate) fn rewrite_edge(
    edge: &DepEdge,
    new: ConvergedTarget<'_>,
    cfg: &CascadeConfig,
) -> Result<RewriteOutcome, GraphError> {
    let eco = manifest_ecosystem(&edge.from_manifest);
    match rewrite_spec(&edge.spec, new, eco, cfg) {
        RewriteOutcome::LeftAlone(_) if edge.kind != DepKind::Dev => Err(GraphError::UnrewritableRange {
            dependent: edge.from.display_name(),
            dependency: edge.to.display_name(),
            spec: edge.spec.render(),
            version: new.version().render().to_string(),
            manifest: edge.from_manifest.display().to_string(),
        }),
        outcome => Ok(outcome),
    }
}

pub(crate) fn rewrite_spec(
    original: &DepSpec,
    new: ConvergedTarget<'_>,
    eco: Ecosystem,
    cfg: &CascadeConfig,
) -> RewriteOutcome {
    let new = new.version();
    if !cfg.preserve_npm_ranges && eco == Ecosystem::Npm && !matches!(original, DepSpec::WorkspaceProtocol(_)) {
        return RewriteOutcome::Rewritten(DepSpec::Exact(new.clone()));
    }

    // A rewrite that still excludes `new` is no rewrite: the dependent would publish a range its dependency cannot meet.
    match callisto_manifests::round_trip(eco, original, new)
        .filter(|rewritten| matches!(coverage(rewritten, new), Ok(Coverage::Covers | Coverage::Unknown)))
    {
        Some(rewritten) => RewriteOutcome::Rewritten(rewritten),
        _ => RewriteOutcome::LeftAlone(Diagnostic {
            code: DiagnosticCode::RangeNotRoundTrippable,
            severity: DiagnosticSeverity::Warning,
            message: format!(
                "spec `{}` could not be round-tripped toward version `{}`",
                original.render(),
                new.render()
            ),
            package: None,
            path: None,
            governed_by: Some(ConfigKey::CASCADE_PRESERVE_NPM_RANGES),
            escalated_by: None,
        }),
    }
}

#[cfg(test)]
mod tests;
