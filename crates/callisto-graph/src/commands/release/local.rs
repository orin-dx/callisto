//! The local `callisto release` route: select every unreleased package and
//! derive its intent, for both the preview and the run.

use callisto_model::{CommandRunner, ManifestFormat, PublishTarget, ReleaseIntentV1, ReleasePackageId, SourceIdentity};

use crate::{DependencyResolver, GraphError, Workspace};

use super::capability::{
    derive_release_intent_unmoved, names_taken_by_other_projects, observe_source, published_packages,
    unsatisfied_packages, ReleaseCheckout, UncheckedName,
};
use super::derive::{derive_release_intent_with_prepared, ArtifactBuildPolicy, GitRemoteRequirement};

/// How a local release observes its source commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalReleaseSource {
    /// `--dry-run`: HEAD's commit, whatever the worktree state.
    Preview,
    /// A real run: HEAD's commit from a clean worktree, on any branch.
    Trusted,
}

/// Why a workspace must release through the CI plan/build/execute route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CiReleaseRoute {
    /// The workspace declares `[[release.artifact]]` slots.
    ArtifactSlots,
    /// A package ships napi or maturin platform builds.
    PlatformPackage { package: String },
}

impl std::fmt::Display for CiReleaseRoute {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CiReleaseRoute::ArtifactSlots => formatter.write_str("the workspace declares [[release.artifact]] slots"),
            CiReleaseRoute::PlatformPackage { package } => {
                write!(formatter, "package `{package}` ships napi/maturin platform builds")
            }
        }
    }
}

/// The reason this workspace cannot release locally, if any.
pub fn ci_release_route<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
) -> Result<Option<CiReleaseRoute>, GraphError> {
    if workspace
        .config
        .product_release
        .as_ref()
        .is_some_and(|release| !release.artifacts.is_empty())
    {
        return Ok(Some(CiReleaseRoute::ArtifactSlots));
    }
    if let Some(package) = workspace.graph.packages().find(|package| {
        super::derive::is_platform_package(package) || workspace.identity.platforms_of(&package.id).next().is_some()
    }) {
        return Ok(Some(CiReleaseRoute::PlatformPackage {
            package: package.id.display_name(),
        }));
    }
    let matrix = crate::commands::matrix(workspace, &crate::commands::MatrixOptions::default())?;
    Ok(matrix
        .platform_targets
        .keys()
        .next()
        .map(|package| CiReleaseRoute::PlatformPackage {
            package: package.clone(),
        }))
}

/// What it takes to ask `origin` which of a package's last-release tags it holds.
///
/// Built from the loaded workspace without touching the network, so the one `git ls-remote` in [`Self::missing`] can
/// run beside the rest of the plan.
#[derive(Clone, Debug)]
pub struct OriginTagProbe {
    remote: super::binding::PreparedGitRemote,
    cwd: std::path::PathBuf,
    tags: std::collections::BTreeSet<String>,
}

/// The probe for `workspace`'s last-release tags, or `None` when there is no `origin` push URL or nothing is tagged.
pub fn origin_tag_probe<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
) -> Result<Option<OriginTagProbe>, GraphError> {
    let Some(remote) = workspace.origin()?.preview() else {
        return Ok(None);
    };
    let tags = workspace.tags()?;
    let names: std::collections::BTreeSet<String> = workspace
        .graph
        .packages()
        .filter_map(|package| tags.last_tag(&package.id))
        .map(|tag| tag.name.as_str().to_owned())
        .collect();
    Ok((!names.is_empty()).then(|| OriginTagProbe {
        remote,
        cwd: workspace.root.clone(),
        tags: names,
    }))
}

impl OriginTagProbe {
    /// The tags that name a package's last release here but are missing from one of `origin`'s push destinations.
    ///
    /// A release that tagged locally and then failed to push leaves exactly this, and a later rerun on another commit
    /// treats the tagged version as finished, so the remote tag and the forge release never happen. Best effort: when
    /// any destination cannot be read, nothing is reported.
    pub fn missing<R: CommandRunner>(&self, runner: &R) -> Vec<String> {
        let references: Vec<String> = self.tags.iter().map(|name| format!("refs/tags/{name}")).collect();
        let references: Vec<&str> = references.iter().map(String::as_str).collect();
        // Quiet: an unreachable remote reports nothing, so git's own "unable to access" must not reach the terminal.
        let Ok(reads) = self.remote.read_each(&self.cwd, runner, &references) else {
            return Vec::new();
        };
        let Some(reads) = reads.into_iter().collect::<Option<Vec<String>>>() else {
            return Vec::new();
        };
        let held = |stdout: &str, name: &str| {
            stdout
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .filter_map(|(_, reference)| reference.strip_prefix("refs/tags/"))
                .any(|found| found.strip_suffix("^{}").unwrap_or(found) == name)
        };
        let on_remote: std::collections::BTreeSet<&str> = self
            .tags
            .iter()
            .filter(|name| reads.iter().all(|stdout| held(stdout, name)))
            .map(String::as_str)
            .collect();
        self.tags
            .iter()
            .filter(|name| !on_remote.contains(name.as_str()))
            .cloned()
            .collect()
    }
}

/// A derived local release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalReleasePlan {
    pub intent: ReleaseIntentV1,
    /// A preview only: why `origin` cannot bind tags, so they carry no remote and a run would refuse.
    pub tags_unbound: Option<crate::error::OriginRefusal>,
    /// First releases whose registry could not be asked whether another project holds their version; empty when the
    /// plan did not check names.
    pub names_unchecked: Vec<UncheckedName>,
    /// Advisory findings from derivation (e.g. an artifact owner selected without its product).
    pub diagnostics: Vec<callisto_model::Diagnostic>,
}

/// The tagged releases on HEAD whose operations are not all observed satisfied: a rerun finishes them.
///
/// A tag proves only that the tag was created. Releases tagged on an older commit are settled and
/// never observed, so only a rerun at the release commit reaches the providers.
fn incomplete_tagged_releases<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    mode: LocalReleaseSource,
    observation: Observation,
) -> Result<std::collections::BTreeSet<ReleasePackageId>, GraphError> {
    let head = workspace.git_access().head_sha()?;
    let tagged: std::collections::BTreeSet<ReleasePackageId> =
        crate::commands::release_decision::releases_tagged_at(workspace, &head)?
            .into_iter()
            .map(|entry| entry.package)
            .collect();
    if tagged.is_empty() {
        return Ok(tagged);
    }
    // Without an `origin` push URL a preview cannot observe anything, so it cannot call a tagged release finished.
    if observation == Observation::Never
        || (mode == LocalReleaseSource::Preview && workspace.origin()?.preview().is_none())
    {
        return Ok(tagged);
    }
    // Reuses the HEAD already read above: a second read is one more git process.
    let source = match mode {
        LocalReleaseSource::Preview => SourceIdentity::GitCommit { sha: head },
        LocalReleaseSource::Trusted => observe_source(workspace, ReleaseCheckout::AnyHead)?,
    };
    // The roster a run would plan with every tagged release still open, so a dependency left untagged by the
    // failed run is part of it and the dependency checks see the same packages as the real derivation.
    let Some(decision) = crate::commands::release_decision::derive_release_roster(workspace, &[], &tagged)? else {
        return Ok(Default::default());
    };
    let (_, prepared) = derive_release_intent_with_prepared(workspace, &decision, source, None, &mut Vec::new())?;
    Ok(unsatisfied_packages(
        &workspace.root,
        workspace.runner,
        &prepared,
        &tagged,
    ))
}

/// The packages in `decision` this repository has never tagged.
fn first_release_packages<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &callisto_model::ReleaseDecisionV1,
) -> Result<std::collections::BTreeSet<ReleasePackageId>, GraphError> {
    let owners = crate::commands::release_decision::ReleaseOwners::of(workspace)?;
    first_release_packages_with_owners(workspace, decision, &owners)
}

fn first_release_packages_with_owners<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &callisto_model::ReleaseDecisionV1,
    owners: &crate::commands::release_decision::ReleaseOwners<'_>,
) -> Result<std::collections::BTreeSet<ReleasePackageId>, GraphError> {
    let tags = workspace.tags()?;
    Ok(decision
        .entries()
        .iter()
        .filter(|entry| {
            owners
                .get(&entry.package)
                .is_some_and(|package| tags.last_tag(&package.id).is_none())
        })
        .map(|entry| entry.package.clone())
        .collect())
}

/// Refuses a first release to crates.io of a crate that lacks the metadata crates.io requires.
///
/// Cargo only warns about it locally; crates.io rejects the upload, which can land after other packages published.
pub(super) fn refuse_a_crate_crates_io_would_reject<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &callisto_model::ReleaseDecisionV1,
) -> Result<(), GraphError> {
    let owners = crate::commands::release_decision::ReleaseOwners::of(workspace)?;
    let first_releases = first_release_packages_with_owners(workspace, decision, &owners)?;
    let mut reads = callisto_manifests::WorkspaceReads::default();
    let mut root_documents: std::collections::HashMap<std::path::PathBuf, Option<toml_edit::DocumentMut>> =
        std::collections::HashMap::new();
    for id in first_releases {
        let Some(package) = owners.get(&id) else {
            continue;
        };
        if !package.publish_to.contains(&PublishTarget::CratesIo) {
            continue;
        }
        let Some(manifest) = package
            .canonical_manifests()
            .find(|manifest| manifest.format == ManifestFormat::CargoToml)
            .map(|manifest| manifest.path.clone())
        else {
            continue;
        };
        let Some(text) = callisto_manifests::read_manifest_text(&workspace.root)(&manifest)? else {
            continue;
        };
        let document = callisto_manifests::parse_manifest(&manifest, &text)?;
        let root = reads.enclosing(
            &manifest,
            &document,
            callisto_manifests::read_manifest_text(&workspace.root),
        )?;
        let root_document = match root {
            Some(root) => {
                if !root_documents.contains_key(&root) {
                    let parsed = callisto_manifests::read_manifest_text(&workspace.root)(&root)?
                        .map(|text| callisto_manifests::parse_manifest(&root, &text))
                        .transpose()?;
                    root_documents.insert(root.clone(), parsed);
                }
                root_documents.get(&root).and_then(Option::as_ref)
            }
            None => None,
        };
        let missing = callisto_manifests::missing_crates_io_metadata(&document, root_document);
        if !missing.is_empty() {
            return Err(GraphError::ReleaseMetadataMissing {
                package: id.to_string(),
                missing: missing.join(" and "),
            });
        }
    }
    Ok(())
}

/// Refuses a first release whose name another project already owns, and returns the first releases it could not check.
///
/// A package this repository has never tagged has no history here, so a version of it that the registry already holds
/// under a different repository is that project's, not ours; adopting it would tag this commit as their release.
/// A package that has a tag is left alone: its published versions are its own history.
fn refuse_a_name_another_project_owns<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &callisto_model::ReleaseDecisionV1,
    source: &SourceIdentity,
    mode: LocalReleaseSource,
) -> Result<Vec<UncheckedName>, GraphError> {
    let first_releases = first_release_packages(workspace, decision)?;
    // Without an `origin` push URL a preview cannot tell whose repository the registry names.
    if first_releases.is_empty() || (mode == LocalReleaseSource::Preview && workspace.origin()?.preview().is_none()) {
        return Ok(Vec::new());
    }
    let (_, prepared) =
        derive_release_intent_with_prepared(workspace, decision, source.clone(), None, &mut Vec::new())?;
    let check = names_taken_by_other_projects(&workspace.root, workspace.runner, &prepared, &first_releases)?;
    match check.taken.into_iter().next() {
        Some(taken) => Err(GraphError::ReleaseNameTaken {
            package: taken.package.to_string(),
            version: taken.version,
            registry_repository: taken.registry_repository,
            origin: taken.origin,
        }),
        None => Ok(check.unchecked),
    }
}

/// Refuses to tag a version the registry already holds while its package has moved on since the commit that set it.
///
/// A release that stopped after publishing leaves exactly this state. A rerun on a later commit would tag code that
/// was never published, so it finishes from the version commit instead. Nothing is observed unless a package moved.
fn refuse_a_published_version_left_behind<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &callisto_model::ReleaseDecisionV1,
    resumable: &std::collections::BTreeSet<ReleasePackageId>,
    source: &SourceIdentity,
    mode: LocalReleaseSource,
    observation: Observation,
) -> Result<(), GraphError> {
    if observation == Observation::Never {
        return Ok(());
    }
    let moved = super::version_commit::packages_moved_past_their_version(workspace, decision, resumable)?;
    // Without an `origin` push URL a preview cannot observe the registry either.
    if moved.is_empty() || (mode == LocalReleaseSource::Preview && workspace.origin()?.preview().is_none()) {
        return Ok(());
    }
    let (_, prepared) =
        derive_release_intent_with_prepared(workspace, decision, source.clone(), None, &mut Vec::new())?;
    let among = moved.iter().flat_map(|moved| moved.packages.iter().cloned()).collect();
    let published = published_packages(&workspace.root, workspace.runner, &prepared, &among)?;
    match moved.into_iter().find_map(|moved| {
        moved
            .packages
            .into_iter()
            .find(|id| published.contains(id))
            .map(|package| (package, moved.version, moved.version_commit))
    }) {
        Some((package, version, version_commit)) => {
            let (since, fix) = match version_commit {
                Some(commit) => {
                    let short: String = commit.chars().take(12).collect();
                    (
                        format!("{short}, the commit that set it"),
                        format!("Check out {short} (`git checkout --detach {short}`) and run `callisto release` again to finish that release. Releasing from here would tag code that was not published."),
                    )
                }
                None => (
                    "the commit that set it, which this history does not show".to_owned(),
                    "Check out the commit that was published and run `callisto release` again, or tag that commit by hand. Releasing from here could tag code that was not published.".to_owned(),
                ),
            };
            Err(GraphError::ReleasePublishedVersionMoved {
                package: package.to_string(),
                version,
                since,
                fix,
            })
        }
        None => Ok(()),
    }
}

/// The plan for every unreleased package (or exactly `selections`) of an already-loaded workspace, e.g. one built from an
/// in-memory config.
///
/// This looks at no registry for a name another project owns, so a caller that must stay offline, such as the plan
/// `init` previews, can use it; [`plan_loaded_release`] does look.
pub fn plan_workspace_release<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selections: &[ReleasePackageId],
    mode: LocalReleaseSource,
) -> Result<Option<LocalReleasePlan>, GraphError> {
    plan_release(workspace, selections, mode, false, Observation::Registries)
}

/// [`plan_workspace_release`] that never observes a registry or the forge: a tagged release is not asked whether it
/// finished, and a version that has moved is not asked whether it was published. For a caller that has no registry
/// to reach, such as the release PR job. It plans exactly `selections`, with their groups.
pub fn plan_workspace_release_offline<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selections: &[ReleasePackageId],
) -> Result<Option<LocalReleasePlan>, GraphError> {
    plan_release(
        workspace,
        selections,
        LocalReleaseSource::Preview,
        false,
        Observation::Never,
    )
}

/// The one plan derivation behind both `callisto release --dry-run` and `callisto release`, including the registry
/// checks; `None` means nothing is unreleased.
pub fn plan_loaded_release<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selections: &[ReleasePackageId],
    mode: LocalReleaseSource,
) -> Result<Option<LocalReleasePlan>, GraphError> {
    plan_release(workspace, selections, mode, true, Observation::Registries)
}

/// Whether planning may look at a registry to settle what a previous run did.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Observation {
    Registries,
    Never,
}

fn local_source<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    mode: LocalReleaseSource,
) -> Result<SourceIdentity, GraphError> {
    match mode {
        LocalReleaseSource::Preview => Ok(SourceIdentity::GitCommit {
            sha: workspace.git_access().head_sha()?,
        }),
        LocalReleaseSource::Trusted => observe_source(workspace, ReleaseCheckout::AnyHead),
    }
}

fn plan_release<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selections: &[ReleasePackageId],
    mode: LocalReleaseSource,
    check_taken_names: bool,
    observation: Observation,
) -> Result<Option<LocalReleasePlan>, GraphError> {
    let resumable = incomplete_tagged_releases(workspace, mode, observation)?;
    let Some(decision) = crate::commands::release_decision::derive_release_roster(workspace, selections, &resumable)?
    else {
        return Ok(None);
    };
    // Offline, so it runs before any check that asks a registry.
    refuse_a_crate_crates_io_would_reject(workspace, &decision)?;
    let source = local_source(workspace, mode)?;
    let names_unchecked = if check_taken_names {
        refuse_a_name_another_project_owns(workspace, &decision, &source, mode)?
    } else {
        Vec::new()
    };
    refuse_a_published_version_left_behind(workspace, &decision, &resumable, &source, mode, observation)?;
    let remote = match mode {
        LocalReleaseSource::Preview => GitRemoteRequirement::OptionalForPreview,
        LocalReleaseSource::Trusted => GitRemoteRequirement::Required,
    };
    // A local run is its own orchestration: slots bind to the source commit.
    let artifact_policy = match (&workspace.config.product_release, &source) {
        (Some(_), SourceIdentity::GitCommit { sha }) => {
            workspace
                .forge_repository_for(remote)?
                .map(|repository| ArtifactBuildPolicy {
                    repository,
                    workflow_path: callisto_model::RELEASE_COORDINATOR_WORKFLOW_PATH.to_owned(),
                    workflow_commit: sha.clone(),
                })
        }
        _ => None,
    };
    let mut diagnostics = Vec::new();
    // Only a trusted run re-observes the source; a preview takes HEAD's commit as given.
    let recheck = (mode == LocalReleaseSource::Trusted).then_some(ReleaseCheckout::AnyHead);
    let intent = derive_release_intent_unmoved(
        workspace,
        &decision,
        source,
        recheck,
        artifact_policy.as_ref(),
        remote,
        &mut diagnostics,
    )?;
    let tags_unbound = if mode == LocalReleaseSource::Preview
        && intent
            .operations()
            .iter()
            .any(|operation| operation.id().role == callisto_model::ReleaseOperationRole::Tag)
    {
        workspace.origin()?.refusal()
    } else {
        None
    };
    Ok(Some(LocalReleasePlan {
        intent,
        tags_unbound,
        names_unchecked,
        diagnostics,
    }))
}

#[cfg(test)]
mod tests;
