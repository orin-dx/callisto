use std::collections::BTreeMap;
use std::path::Path;

use crate::config::groups::GroupTable;
use crate::error::GraphError;
use crate::napi::{napi_drift, NapiTargetsIndex};
use crate::tags::TagIndex;
use callisto_model::{Diagnostic, GroupName, PackageId, Severity, Version};

#[derive(Clone, Debug, Default)]
pub struct GroupCheckOutcome {
    pub new_members: BTreeMap<GroupName, Vec<PackageId>>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn pre_mutation_checks(
    groups: &GroupTable,
    base: &BTreeMap<PackageId, Version>,
    tags: &TagIndex,
    napi: &NapiTargetsIndex,
    root: &Path,
) -> Result<GroupCheckOutcome, GraphError> {
    let mut outcome = GroupCheckOutcome::default();

    for g in groups.fixed.values() {
        let released: Vec<PackageId> = g
            .package_members()
            .filter(|id| tags.last_tag(id).is_some())
            .cloned()
            .collect();

        let fresh: Vec<PackageId> = g
            .package_members()
            .filter(|id| tags.last_tag(id).is_none())
            .cloned()
            .collect();

        let pairs: Vec<(PackageId, Version)> = released
            .iter()
            .filter_map(|id| base.get(id).map(|v| (id.clone(), v.clone())))
            .collect();
        if pairs.iter().any(|(_, v)| v.grammar() != pairs[0].1.grammar()) {
            return Err(GraphError::GroupGrammarMismatch {
                group: g.name.clone(),
                members: pairs,
            });
        }

        if !fresh.is_empty() {
            outcome.new_members.insert(g.name.clone(), fresh);
        }

        // napi.targets drift cross-check.
        if let Some(declared) = napi.declared_for(&g.name) {
            outcome.diagnostics.extend(napi_drift(g, declared, root));
        }
    }

    Ok(outcome)
}

/// The version `package` is bumped from: its pinned `pre.json` `initialVersions` entry in pre mode, else `current`.
pub fn bump_base<'a>(
    package: &PackageId,
    current: &'a Version,
    pre: Option<&'a callisto_model::format::PreState>,
) -> &'a Version {
    match pre {
        Some(pre) if pre.mode == callisto_model::format::PreMode::Pre => {
            crate::pre_initial_version(pre, package).unwrap_or(current)
        }
        _ => current,
    }
}

/// Bumps `from` (see [`bump_base`]) by `severity`, grammar-aware (SemVer vs PEP 440); in pre mode the prerelease
/// counter continues from `current`, the live on-disk version. Rejects any result that sorts behind `from` or, in pre
/// mode, behind `current`.
pub fn versioned_bump(
    package: &PackageId,
    from: &Version,
    current: &Version,
    severity: Severity,
    pre: Option<&callisto_model::format::PreState>,
) -> Result<Version, GraphError> {
    let versioning = callisto_model::format::versioning_for(from.grammar())
        .ok_or(callisto_model::format::BumpError::UnsupportedGrammar {
            grammar: from.grammar(),
        })
        .map_err(GraphError::Bump)?;
    let regression = |to: Version, from: &Version| GraphError::VersionRegression {
        package: package.clone(),
        from: from.clone(),
        to,
    };

    let next = match pre {
        Some(pre) if pre.mode == callisto_model::format::PreMode::Pre => {
            let mut next = versioning
                .bump_prerelease(from, severity, &pre.tag, current)
                .map_err(GraphError::Bump)?;
            // A lower severity than the live prerelease already carries (its changeset is recorded, not re-named)
            // must not downgrade it: raise to the lowest severity whose result is not behind the live version.
            for floor in [Severity::Minor, Severity::Major] {
                if !matches!(Version::compare(&next, current), Ok(std::cmp::Ordering::Less)) || floor <= severity {
                    continue;
                }
                next = versioning
                    .bump_prerelease(from, floor, &pre.tag, current)
                    .map_err(GraphError::Bump)?;
            }
            if matches!(Version::compare(&next, current), Ok(std::cmp::Ordering::Less)) {
                return Err(regression(next, current));
            }
            next
        }
        _ => versioning.bump(from, severity).map_err(GraphError::Bump)?,
    };

    if matches!(Version::compare(&next, from), Ok(std::cmp::Ordering::Less)) {
        return Err(regression(next, from));
    }
    Ok(next)
}

/// The highest of `members`' versions under `version_of`, with its member; E107 when two use different grammars.
fn highest<'m>(
    group: &GroupName,
    members: &'m [PackageId],
    base: &BTreeMap<PackageId, Version>,
    version_of: impl Fn(&PackageId) -> Version,
) -> Result<(&'m PackageId, Version), GraphError> {
    let mut best: Option<(&PackageId, Version)> = None;
    for id in members {
        let v = version_of(id);
        let higher = match best.as_ref().map(|(_, b)| Version::compare(&v, b)) {
            None => true,
            Some(Ok(ordering)) => ordering.is_gt(),
            Some(Err(_)) => {
                return Err(GraphError::GroupGrammarMismatch {
                    group: group.clone(),
                    members: members
                        .iter()
                        .filter_map(|m| base.get(m).map(|v| (m.clone(), v.clone())))
                        .collect(),
                })
            }
        };
        if higher {
            best = Some((id, v));
        }
    }
    Ok(best.expect("a group that releases has at least one package member"))
}

fn base_of<'a>(base: &'a BTreeMap<PackageId, Version>, id: &PackageId) -> &'a Version {
    base.get(id)
        .expect("group members resolve to workspace packages, which all have a base version")
}

/// `member`'s version under `severity`: the group's highest bump base bumped by it, the prerelease counter continuing
/// from `current`.
fn group_bump(
    group: &GroupName,
    members: &[PackageId],
    member: &PackageId,
    current: &Version,
    base: &BTreeMap<PackageId, Version>,
    severity: Severity,
    pre: Option<&callisto_model::format::PreState>,
) -> Result<Version, GraphError> {
    let (_, from) = highest(group, members, base, |id| bump_base(id, base_of(base, id), pre).clone())?;
    versioned_bump(member, &from, current, severity, pre)
}

/// A fixed group's one shared version: its highest member version bumped by the group's severity.
pub fn fixed_group_target(
    group: &GroupName,
    members: &[PackageId],
    base: &BTreeMap<PackageId, Version>,
    severity: Severity,
    pre: Option<&callisto_model::format::PreState>,
) -> Result<Version, GraphError> {
    let (anchor, current) = highest(group, members, base, |id| base_of(base, id).clone())?;
    group_bump(group, members, anchor, &current, base, severity, pre)
}

/// A releasing linked-group member's version: the group's highest member version bumped by the group's severity.
pub fn linked_member_target(
    group: &GroupName,
    members: &[PackageId],
    member: &PackageId,
    base: &BTreeMap<PackageId, Version>,
    severity: Severity,
    pre: Option<&callisto_model::format::PreState>,
) -> Result<Version, GraphError> {
    group_bump(group, members, member, base_of(base, member), base, severity, pre)
}

#[cfg(test)]
mod tests;
