//! Merged release commits whose release never finished.
//!
//! A release publishes to the registries first, creates a package's tag only after they confirm, and publishes its
//! GitHub release last. So a release is finished exactly when every package in its committed decision has its tag and
//! every package its release commit released to GitHub has a published release. Both are cheap to read, which lets
//! this look at old release commits without planning from them.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use callisto_model::{
    CommandRunner, CommitSha, PublishTarget, ReleaseDecisionEntry, ReleaseDecisionV1, ReleasePackageId, TagName,
    Version,
};

use super::github::{github_release_for_tag, GitHubReleaseLookup};
use super::provider::ProviderContext;
use super::GitRemoteRequirement;
use crate::commands::git_batch::{batch_blobs, BatchBlob};
use crate::commands::release_decision::{normalized_git_path, object_at, tag_of_version, ReleaseOwners};
use crate::config::resolve::CONFIG_FILE;
use crate::{DependencyResolver, GraphError, IgnoreWalkLocator, ManifestWalkResolver, Workspace};

/// Number of release commits whose decision and config blobs are read in one `git cat-file --batch`.
const BLOB_BATCH_CHUNK: usize = 8;

/// A merged release the committed decision describes that has not finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRelease {
    /// The release commit: the source to release.
    pub source: CommitSha,
    pub packages: Vec<(ReleasePackageId, Version)>,
    /// What the release should have produced and did not: tags, and GitHub releases that are missing or still drafts.
    pub missing: Vec<String>,
}

/// The unfinished releases among the last `limit` commits on HEAD's first-parent line that wrote the decision at
/// `decision_path`, oldest first. Scanning newest to oldest stops at the first finished release, since releases are
/// sequential and anything older was released before it. With `from`, only that release commit and newer ones count.
pub fn pending_releases<'a, R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'a, R, D>,
    decision_path: &Path,
    limit: usize,
    from: Option<&CommitSha>,
) -> Result<Vec<PendingRelease>, GraphError> {
    let git = workspace.git_access();
    let mut commits = git.first_parent_commits_touching(&[decision_path.to_path_buf()])?;
    if let Some(from) = from {
        let at = commits
            .iter()
            .position(|commit| commit == from.as_str())
            .ok_or_else(|| GraphError::PendingFromNotReleaseCommit {
                commit: from.as_str().to_owned(),
            })?;
        commits.truncate(at + 1);
    }

    // Unreadable means the source's config is loaded instead, which costs only time.
    let current_config = callisto_model::strict_fs::read_optional(&workspace.root.join(CONFIG_FILE))
        .ok()
        .flatten();
    // No GitHub repository means no GitHub release to check; failing to read `origin` is an error, not that.
    let forge = workspace
        .forge_repository_for(GitRemoteRequirement::OptionalForPreview)?
        .map(|repository| repository.as_slug());
    let context = ProviderContext::new(&workspace.root, workspace.runner, None);
    let current_owners = ReleaseOwners::of(workspace)?;
    let decision_git_path = normalized_git_path(decision_path)?;
    // Memoize historical workspace loads by config text so commits sharing a `callisto.toml` walk the tree once.
    let mut source_workspaces: HashMap<Option<String>, Option<Workspace<'a, R, ManifestWalkResolver>>> = HashMap::new();

    let commits: Vec<String> = commits.into_iter().take(limit).collect();
    let mut pending = Vec::new();
    let mut done = false;
    for chunk in commits.chunks(BLOB_BATCH_CHUNK) {
        let mut objects = Vec::with_capacity(chunk.len() * 2);
        for commit in chunk {
            objects.push(object_at(commit, &decision_git_path));
            objects.push(object_at(commit, CONFIG_FILE));
        }
        let blobs = batch_blobs(git, &objects)?;
        for (commit, [decision_blob, config_blob]) in chunk.iter().zip(blobs.as_chunks::<2>().0) {
            let source = CommitSha::parse(commit).map_err(|error| GraphError::ReleaseInvariant {
                detail: format!("git named the release commit `{commit}`: {error}"),
            })?;
            // A commit that removed the decision reverted it, withdrawing every older release.
            let BatchBlob::Blob(text) = decision_blob else {
                done = true;
                break;
            };
            let decode_error = |error: serde_json::Error| GraphError::ReleaseDecisionDecode {
                path: decision_path.to_path_buf(),
                message: error.to_string(),
            };
            let released: ReleasedEntries = serde_json::from_str(text).map_err(decode_error)?;
            let source_config = match config_blob {
                BatchBlob::Blob(cfg) => Some(cfg.clone()),
                BatchBlob::Missing => None,
            };
            let missing = if source_config != current_config {
                let configured = source_workspaces
                    .entry(source_config)
                    .or_insert_with_key(|config| source_workspace(workspace, config.as_deref()));
                match configured.as_ref() {
                    Some(source_ws) => release_gaps(
                        workspace,
                        &current_owners,
                        source_ws,
                        &context,
                        forge.as_deref(),
                        &released.entries,
                    )?,
                    None => release_gaps(
                        workspace,
                        &current_owners,
                        workspace,
                        &context,
                        forge.as_deref(),
                        &released.entries,
                    )?,
                }
            } else {
                release_gaps(
                    workspace,
                    &current_owners,
                    workspace,
                    &context,
                    forge.as_deref(),
                    &released.entries,
                )?
            };
            if missing.is_empty() {
                done = true;
                break;
            }
            // Only an unfinished release is released again, so only its decision must be one this build writes.
            let decision: ReleaseDecisionV1 = serde_json::from_str(text).map_err(decode_error)?;
            pending.push(PendingRelease {
                source,
                packages: decision
                    .entries()
                    .iter()
                    .map(|entry| (entry.package.clone(), entry.target_version.clone()))
                    .collect(),
                missing,
            });
        }
        if done {
            break;
        }
    }
    pending.reverse();
    Ok(pending)
}

/// The packages any build's committed decision released, enough to tell whether that release finished.
#[derive(serde::Deserialize)]
struct ReleasedEntries {
    entries: Vec<ReleaseDecisionEntry>,
}

/// The workspace as a release commit's `callisto.toml` configured it, since its release produces what that config
/// asked for. `None` when this build cannot apply that config, so the current one answers.
fn source_workspace<'a, R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'a, R, D>,
    config: Option<&str>,
) -> Option<Workspace<'a, R, ManifestWalkResolver>> {
    let root = &workspace.root;
    let config = crate::config::resolve::load_text(root, config).ok()?;
    Workspace::load_with_config(root.clone(), config, &IgnoreWalkLocator::new(root), workspace.runner).ok()
}

/// What the release of `entries` should have produced and has not: `current` decides which packages can still be
/// released, and `source`, configured as their release commit was, what each had to produce.
fn release_gaps<R: CommandRunner, D: DependencyResolver, S: DependencyResolver>(
    current: &Workspace<'_, R, D>,
    owners: &ReleaseOwners<'_>,
    source: &Workspace<'_, R, S>,
    context: &ProviderContext<'_>,
    forge: Option<&str>,
    entries: &[ReleaseDecisionEntry],
) -> Result<Vec<String>, GraphError> {
    let mut gaps = Vec::new();
    let mut seen = BTreeSet::new();
    let required = ReleaseOwners::of(source)?;
    for entry in entries {
        // A package that is gone, or published nowhere now or at its release, has no tag to wait for.
        let Some(package) = owners.get(&entry.package) else {
            continue;
        };
        if !package.is_release_point() {
            continue;
        }
        // A package the release commit's config does not find in today's tree is judged by today's config.
        let (package, tags) = match required.get(&entry.package) {
            Some(required) => (required, source.tags()?),
            None => (package, current.tags()?),
        };
        if !package.is_release_point() {
            continue;
        }
        let expected = tags.template(&package.id).render(&entry.target_version).to_string();
        // A package with several identities has one tag.
        if !seen.insert(expected.clone()) {
            continue;
        }
        let Some(tag) = tag_of_version(tags, &package.id, &entry.target_version) else {
            gaps.push(format!("tag {expected}"));
            continue;
        };
        if package.publish_to.contains(&PublishTarget::GitHubRelease)
            && let (Some(repository), Ok(name)) = (forge, TagName::parse(&tag))
            && !release_is_published(current, context, repository, &name)
        {
            gaps.push(format!("published GitHub release for {tag}"));
        }
    }
    Ok(gaps)
}

/// A release that cannot be read counts as not published, so the release is rerun: that adopts what already landed.
fn release_is_published<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    context: &ProviderContext<'_>,
    repository: &str,
    tag: &TagName,
) -> bool {
    matches!(
        github_release_for_tag(&workspace.root, workspace.runner, context.sleeper(), repository, tag),
        Ok(GitHubReleaseLookup::Found(value)) if value.get("draft").and_then(serde_json::Value::as_bool) != Some(true)
    )
}

#[cfg(test)]
mod tests;
