use callisto_model::{CommandRunner, SnapshotReport, PACKAGE_REPORT_SCHEMA_VERSION};

use crate::error::GraphError;
use crate::plan::VersionPlan;
use crate::resolver::DependencyResolver;
use crate::Workspace;

/// The rule for a tag that becomes part of a pre-release version: one identifier of letters, digits and `-`.
/// With `dotted` (`pre enter`, where a counter is appended) it is dot-separated non-empty identifiers.
pub fn validate_tag(tag: &str, dotted: bool) -> Result<(), GraphError> {
    let identifier = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let valid = if dotted {
        !tag.is_empty() && semver::Prerelease::new(tag).is_ok()
    } else {
        identifier(tag)
    };
    if !valid {
        return Err(GraphError::TagInvalid { tag: tag.to_owned() });
    }
    Ok(())
}

pub fn plan_snapshot<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    tag: &str,
) -> Result<(VersionPlan, SnapshotReport), GraphError> {
    validate_tag(tag, false)?;
    // Resolve HEAD for real rather than faking it, so unrelated snapshot runs never collide.
    let sha = ws.git_access().head_sha()?;
    let sha_short = sha.short();

    // Label for the report only; each package's actual version is built in its own grammar below.
    let snapshot_tag = format!("0.0.0-{tag}-{sha_short}");
    let base_versions = ws.base_versions()?;
    // No severity cascade to seed here; `ws.tags()` only checks the propagate-failure invariant below.
    ws.tags()?;

    let mut bumps = Vec::new();
    let mut plan_bumps = Vec::new();

    let mut snapshot_versions = std::collections::BTreeMap::new();

    for pkg in ws.graph.packages() {
        let from = base_versions.get(&pkg.id).cloned().ok_or_else(|| {
            GraphError::Manifest(callisto_model::ManifestError::MissingField {
                path: pkg.manifests.first().map(|m| m.path.clone()).unwrap_or_default(),
                field: "version",
            })
        })?;
        let grammar = pkg.version_grammar()?;
        let snapshot_ver = snapshot_version_for(grammar, tag, sha_short)?;
        snapshot_versions.insert(pkg.id.clone(), snapshot_ver.clone());

        let mut writes = Vec::new();
        for decl in &pkg.manifests {
            if decl.role == callisto_model::ManifestRole::Canonical {
                writes.push(crate::plan::VersionWriteTarget::Manifest(decl.path.clone()));
            }
        }

        plan_bumps.push(crate::plan::PlannedBump {
            package: pkg.id.clone(),
            from: from.clone(),
            to: snapshot_ver.clone(),
            severity: callisto_model::Severity::Patch,
            governed_by: None,
            trigger: None,
            writes,
        });

        bumps.push(callisto_model::BumpRecord {
            package: pkg.canonical_id(),
            from,
            to: snapshot_ver.clone(),
            severity: callisto_model::Severity::Patch,
            governed_by: None,
            reason: None,
        });
    }

    let (rewrites, mut diagnostics) =
        crate::cascade::snapshot_rewrites(&ws.graph, snapshot_versions.clone(), &ws.config.cascade)?;
    ws.report_ids().diagnostics(&mut diagnostics);

    let (platform_writes, optional_dep_updates) =
        crate::commands::version::platform_version_writes(ws, &snapshot_versions)?;

    let plan = VersionPlan {
        bumps: plan_bumps,
        rewrites,
        platform_writes,
        optional_dep_updates,
        changelog_writes: Vec::new(),
        consumed_changesets: Vec::new(),
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: diagnostics.clone(),
    };

    let report = SnapshotReport {
        schema_version: PACKAGE_REPORT_SCHEMA_VERSION,
        snapshot_tag,
        bumps,
        diagnostics,
    };

    Ok((plan, report))
}

/// Builds a package's snapshot version in its own grammar: `0.0.0-<tag>-<sha>` for SemVer,
/// the equivalent PEP 440 dev/local form `0.0.0.dev0+<tag>.<sha>` for Pep440.
const SNAPSHOT_SEMVER_PREFIX: &str = "0.0.0-";
const SNAPSHOT_PEP440_PREFIX: &str = "0.0.0.dev0+";

/// Whether `version` has the shape `snapshot` writes; a snapshot is never tagged or published.
pub(crate) fn is_snapshot_version(version: &callisto_model::Version) -> bool {
    let rendered = version.render();
    rendered.starts_with(SNAPSHOT_SEMVER_PREFIX) || rendered.starts_with(SNAPSHOT_PEP440_PREFIX)
}

fn snapshot_version_for(
    grammar: callisto_model::VersionGrammar,
    tag: &str,
    sha_short: &str,
) -> Result<callisto_model::Version, GraphError> {
    let raw = match grammar {
        callisto_model::VersionGrammar::SemVer => format!("{SNAPSHOT_SEMVER_PREFIX}{tag}-{sha_short}"),
        callisto_model::VersionGrammar::Pep440 => format!("{SNAPSHOT_PEP440_PREFIX}{tag}.{sha_short}"),
    };
    callisto_model::Version::parse(&raw, grammar).map_err(|err| {
        GraphError::Bump(callisto_model::format::BumpError::ComputedVersionInvalid {
            raw,
            message: err.message,
        })
    })
}

#[cfg(test)]
mod tests;
