use std::collections::BTreeMap;

use callisto_model::{
    CommandRunner, Diagnostic, DiagnosticCode, DiagnosticSeverity, Package, PackageId, Severity, StatusReport,
    PACKAGE_REPORT_SCHEMA_VERSION,
};

use crate::aggregate::{resolve_target_package, LoadedChangeset};
use crate::changed::changed_since_last_tag;
use crate::commands::escalate;
use crate::commands::version::{plan_version, VersionOptions};
use crate::error::GraphError;
use crate::identity::IdentityIndex;
use crate::infer::SeverityInference;
use crate::resolver::DependencyResolver;
use crate::Workspace;

#[derive(Clone, Debug, Default)]
pub struct StatusOptions {
    pub strict: bool,
    /// Report packages changed since where this ref and `HEAD` diverged that nothing releases.
    pub since: Option<String>,
}

/// Per-package pending changeset names.
type PendingChangesets = BTreeMap<PackageId, Vec<String>>;

/// Resolves each changeset entry to at most one package through the identity index -- the
/// resolver `callisto version` uses -- and accumulates the pending changeset names per package.
///
/// An unknown or ambiguous entry is skipped here rather than hard-erroring:
/// `changeset_wellformedness_diagnostics` reports both cases as an Error-severity diagnostic.
fn resolve_pending_changesets<'a>(
    packages: impl Iterator<Item = &'a Package> + Clone,
    identity: &IdentityIndex,
    loaded_changesets: &[LoadedChangeset],
) -> Result<PendingChangesets, GraphError> {
    let mut pending: PendingChangesets = BTreeMap::new();
    for lc in loaded_changesets {
        for entry in &lc.changeset.entries {
            let Ok(entry_id) = PackageId::parse(&entry.name) else {
                continue;
            };
            let resolved = match resolve_target_package(packages.clone(), identity, &entry_id) {
                Ok(Some(resolved)) => resolved,
                Ok(None) | Err(GraphError::AmbiguousName { .. }) => continue,
                Err(e) => return Err(e),
            };
            let name = lc
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();
            let names = pending.entry(resolved.id.clone()).or_default();
            if names.last() != Some(&name) {
                names.push(name);
            }
        }
    }
    Ok(pending)
}

pub fn status<R: CommandRunner, D: DependencyResolver, I: SeverityInference>(
    ws: &Workspace<'_, R, D>,
    inference: &I,
    opts: &StatusOptions,
) -> Result<StatusReport, GraphError> {
    let mut packages = Vec::new();
    let ids = ws.report_ids();
    let base_versions = ws.base_versions()?;
    let (loaded_changesets, mut changeset_load_failures) = crate::load_changesets_permissive(&ws.root, &ws.config)?;
    // An unparseable archived note fails the cycle's exit just as a root one fails `version`.
    let (archived_changesets, archive_failures) =
        crate::aggregate::load_archived_changesets_permissive(&ws.root, &ws.config)?;
    changeset_load_failures.extend(archive_failures);
    let tags = ws.tags()?;

    let all_packages: Vec<&Package> = ws.graph.packages().collect();
    let pending = resolve_pending_changesets(all_packages.iter().copied(), &ws.identity, &loaded_changesets)?;

    // Pending severity is `plan_version`'s `PlannedBump.severity`; status computes no cascade of its own.
    let version_opts = VersionOptions {
        strict: opts.strict,
        allow_empty_changesets: true,
    };
    // `plan_version` hard-errors on an ambiguous, unknown, or unparseable changeset entry; status reports diagnostics instead.
    let plan = match plan_version(ws, inference, &version_opts) {
        Ok(plan) => Some(plan),
        Err(
            GraphError::AmbiguousName { .. } | GraphError::ParseChangeset { .. } | GraphError::UnknownPackage { .. },
        ) => None,
        Err(e) => return Err(e),
    };
    let planned_severity: BTreeMap<PackageId, Severity> = plan
        .iter()
        .flat_map(|plan| &plan.bumps)
        .map(|b| (b.package.clone(), b.severity))
        .collect();

    let changed = changed_since_last_tag(&all_packages, tags, ws.git_access())?;

    for pkg in all_packages.iter().copied() {
        let current_version = base_versions.get(&pkg.id).cloned().ok_or_else(|| {
            GraphError::Manifest(callisto_model::ManifestError::MissingField {
                path: pkg.manifests.first().map(|m| m.path.clone()).unwrap_or_default(),
                field: "version",
            })
        })?;
        let last = tags.last_tag(&pkg.id);
        let last_tag = last.map(|t| t.name.clone());
        let last_released_version = last.map(|t| t.version.clone());

        let pkg_changesets = pending.get(&pkg.id).cloned().unwrap_or_default();
        let pending_severity = planned_severity.get(&pkg.id).copied();

        packages.push(callisto_model::StatusPackageRecord {
            package: ids.of(&pkg.id),
            current_version,
            last_tag,
            last_released_version,
            pending_severity,
            changed_since_last_tag: changed[&pkg.id],
            release_trigger: pkg.release_trigger,
            pending_changesets: pkg_changesets,
        });
    }

    let mut diagnostics = ws.graph.diagnostics().to_vec();
    diagnostics.extend(tags.diagnostics.iter().cloned());
    // Fold in every changeset well-formedness diagnostic (EmptyChangeset, UnknownPackage, AmbiguousPackageName,
    // InvalidPackageName).
    // Archived notes are released at the cycle's exit, so a name that stopped resolving fails there too.
    diagnostics.extend(changeset_wellformedness_diagnostics(
        all_packages.iter().copied(),
        &ws.identity,
        &[loaded_changesets.as_slice(), archived_changesets.as_slice()].concat(),
    )?);
    for failure in &changeset_load_failures {
        diagnostics.push(Diagnostic {
            code: DiagnosticCode::ChangesetParseFailed,
            severity: DiagnosticSeverity::Error,
            message: format!("{}: {}", failure.path.display(), failure.source),
            package: None,
            path: Some(failure.path.clone()),
            governed_by: None,
            error_under_strict: false,
        });
    }
    if let Some(since) = &opts.since {
        let changed =
            crate::changed::changed_since_ref(&all_packages, ws.git_access(), since, &ws.config.changesets_dir)?;
        // Only a changeset added or edited since the ref, or a bump inferred from commits, accounts for a change.
        let inferred: std::collections::BTreeSet<&PackageId> = plan.iter().flat_map(|plan| &plan.inferred).collect();
        for id in changed.packages {
            let named = pending
                .get(&id)
                .is_some_and(|names| names.iter().any(|name| changed.changesets.contains(name)));
            if named || inferred.contains(&id) {
                continue;
            }
            diagnostics.push(Diagnostic {
                code: DiagnosticCode::ChangedWithoutChangeset,
                severity: DiagnosticSeverity::Error,
                message: format!(
                    "`{}` changed since `{since}` and no changeset names it; add one with `callisto add`, with severity `none` when the change needs no release",
                    id.display_name()
                ),
                package: Some(id),
                path: None,
                governed_by: None,
                error_under_strict: false,
            });
        }
    }
    // The plan's strict-escalatable warnings, so `status --strict` fails where `version --strict` does.
    for d in plan.iter().flat_map(|plan| &plan.diagnostics) {
        let reported = diagnostics
            .iter()
            .any(|seen| seen.code == d.code && seen.message == d.message);
        if d.error_under_strict && !reported {
            diagnostics.push(d.clone());
        }
    }
    escalate(&mut diagnostics, opts.strict);
    ids.diagnostics(&mut diagnostics);

    let has_changesets = packages.iter().any(|p| !p.pending_changesets.is_empty());
    // Packages with a planned bump, after cascade and groups. A script reads this to detect pending changesets,
    // because `--check` gates on errors only.
    let pending = packages.iter().filter(|p| p.pending_severity.is_some()).count() as u32;

    Ok(StatusReport {
        schema_version: PACKAGE_REPORT_SCHEMA_VERSION,
        has_changesets,
        pending,
        packages,
        diagnostics,
    })
}

/// The per-changeset well-formedness diagnostics: entries shape and package-name resolution. Resolves through the same identity index
/// `resolve_pending_changesets` does, but this scan must never abort early,
/// so an unknown or ambiguous entry becomes a diagnostic instead of an
/// early return.
///
/// An entries-empty changeset is advisory only (`Info`): `@changesets/cli add --empty`
/// produces one deliberately, so it is not a well-formedness problem. A changeset with
/// entries but an empty summary never reaches this scan at all -- `load_changesets_permissive`
/// already rejects that shape at parse time, surfacing it as a `ChangesetParseFailed`
/// diagnostic instead.
fn changeset_wellformedness_diagnostics<'a>(
    packages: impl Iterator<Item = &'a Package> + Clone,
    identity: &IdentityIndex,
    loaded: &[LoadedChangeset],
) -> Result<Vec<Diagnostic>, GraphError> {
    let mut diagnostics = Vec::new();
    for cs in loaded {
        if cs.changeset.entries.is_empty() {
            diagnostics.push(Diagnostic {
                code: DiagnosticCode::EmptyChangeset,
                severity: DiagnosticSeverity::Info,
                message: format!("Changeset `{}` is empty", cs.path.display()),
                package: None,
                path: Some(cs.path.clone()),
                governed_by: None,
                error_under_strict: false,
            });
        }

        for entry in &cs.changeset.entries {
            match PackageId::parse(&entry.name) {
                Ok(id) => match resolve_target_package(packages.clone(), identity, &id) {
                    Ok(None) => {
                        diagnostics.push(Diagnostic {
                            code: DiagnosticCode::UnknownPackage,
                            severity: DiagnosticSeverity::Error,
                            message: format!(
                                "Changeset `{}` references unknown package `{}`",
                                cs.path.display(),
                                entry.name
                            ),
                            package: Some(id),
                            path: Some(cs.path.clone()),
                            governed_by: None,
                            error_under_strict: false,
                        });
                    }
                    Ok(Some(_)) => {}
                    Err(GraphError::AmbiguousName { candidates, .. }) => {
                        let names: Vec<String> = candidates.iter().map(|id| id.display_name().to_string()).collect();
                        diagnostics.push(Diagnostic {
                            code: DiagnosticCode::AmbiguousPackageName,
                            severity: DiagnosticSeverity::Error,
                            message: format!(
                                "Changeset `{}` references ambiguous package `{}` (matches: {})",
                                cs.path.display(),
                                entry.name,
                                names.join(", ")
                            ),
                            package: Some(id),
                            path: Some(cs.path.clone()),
                            governed_by: None,
                            error_under_strict: false,
                        });
                    }
                    Err(e) => return Err(e),
                },
                Err(_) => {
                    diagnostics.push(Diagnostic {
                        code: DiagnosticCode::InvalidPackageName,
                        severity: DiagnosticSeverity::Error,
                        message: format!(
                            "Changeset `{}` contains invalid package name `{}`",
                            cs.path.display(),
                            entry.name
                        ),
                        package: None,
                        path: Some(cs.path.clone()),
                        governed_by: None,
                        error_under_strict: false,
                    });
                }
            }
        }
    }
    Ok(diagnostics)
}

#[cfg(test)]
mod tests;
