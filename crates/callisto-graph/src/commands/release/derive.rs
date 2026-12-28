//! Deriving an immutable intent, and the graph-private inputs beside it.
//!
//! Every fingerprint, operation identity, and artifact slot in a release comes
//! from here, from one fresh observation of the workspace.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use callisto_model::{
    ArtifactSlotId, CanonicalTranscript, CommandRunner, CommitSha, DepKind, Diagnostic, DiagnosticCode,
    DiagnosticSeverity, GitHubRepository, PlatformPackageV1, PublishTarget, RegistryBindingDigest, RegistryBindingId,
    ReleaseDecisionV1, ReleaseInputSnapshotV1, ReleaseIntentV1, ReleaseOperation, ReleaseOperationId, ReleasePackageId,
    ReleasePackageInputV1, SemanticInputDigest, SourceIdentity, Version,
};

use crate::error::{ReleasePreconditionRequirement, ReleaseSelectionInvalidReason, UnsupportedReleaseFeature};
use crate::{DependencyResolver, GraphError, Workspace};

use super::binding::{prepared_registry_binding, PreparedGitRemote};
use super::notes::group_release_notes;
use super::provider::{
    ArtifactUploadOperation, ForgePublishOperation, ForgeReleaseOperation, PreparedOperation, RegistryPublishOperation,
    TagOperation,
};
use crate::commands::registry_argv::npm_default_access;
use crate::commands::release_decision::version_is_tagged;
use crate::toposort::PublishWaits;

/// A package that is itself an npm platform package (its own package.json has
/// `os`+`cpu`). An owner's attached platform manifests do not count.
pub(crate) fn is_platform_package(pkg: &callisto_model::Package) -> bool {
    pkg.manifests.iter().any(|m| {
        matches!(m.role, callisto_model::ManifestRole::Platform { .. })
            && pkg.canonical_manifests().any(|c| c.path == m.path)
    })
}

/// Coordinator-owned identity used to bind a product artifact to the exact
/// workflow revision that built it. This is distinct from a historic release
/// source during recovery.
#[derive(Clone, Debug)]
pub struct ArtifactBuildPolicy {
    pub repository: GitHubRepository,
    pub workflow_path: String,
    pub workflow_commit: CommitSha,
}

pub(crate) type DerivedReleaseInputs = (
    ReleaseInputSnapshotV1,
    Vec<ReleaseOperation>,
    BTreeMap<ReleaseOperationId, PreparedOperation>,
    Option<PreparedGitRemote>,
    Vec<ArtifactSlotId>,
);

pub(crate) struct PreparedDerivation {
    pub(crate) operations: BTreeMap<ReleaseOperationId, PreparedOperation>,
    pub(crate) git_remote: Option<PreparedGitRemote>,
}

/// Whether an `origin` that is missing or not hosted fails derivation or leaves tags unbound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GitRemoteRequirement {
    Required,
    /// A preview only: tag operations are derived without a remote identity.
    OptionalForPreview,
}

/// `diagnostics` accumulates advisory findings from this derivation (e.g. an
/// artifact owner selected without its product); the caller decides whether and
/// where to surface them, since a re-derivation for integrity verification has no
/// use for them.
pub(crate) fn derive_release_intent<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
    source: SourceIdentity,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    remote: GitRemoteRequirement,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<ReleaseIntentV1, GraphError> {
    let (snapshot, operations, _, _, slots) =
        derive_release_inputs_with(workspace, decision, source, artifact_policy, remote, diagnostics)?;
    Ok(ReleaseIntentV1::new(decision.clone(), snapshot, operations, slots)?)
}

/// See [`derive_release_intent`] for `diagnostics`.
pub(crate) fn derive_release_intent_with_prepared<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
    source: SourceIdentity,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(ReleaseIntentV1, PreparedDerivation), GraphError> {
    derive_release_intent_with_prepared_for(
        workspace,
        decision,
        source,
        artifact_policy,
        GitRemoteRequirement::Required,
        diagnostics,
    )
}

/// Derives an intent and its prepared provider operations under `remote`.
pub(crate) fn derive_release_intent_with_prepared_for<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
    source: SourceIdentity,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    remote: GitRemoteRequirement,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(ReleaseIntentV1, PreparedDerivation), GraphError> {
    let (snapshot, operations, prepared, git_remote, slots) =
        derive_release_inputs_with(workspace, decision, source, artifact_policy, remote, diagnostics)?;
    let intent = ReleaseIntentV1::new(decision.clone(), snapshot, operations, slots)?;
    Ok((
        intent,
        PreparedDerivation {
            operations: prepared,
            git_remote,
        },
    ))
}

pub(crate) fn artifact_policy_from_intent(intent: &ReleaseIntentV1) -> Result<Option<ArtifactBuildPolicy>, GraphError> {
    let Some(first) = intent.artifact_slots().first() else {
        return Ok(None);
    };
    let policy = &first.attestation_policy;
    if intent
        .artifact_slots()
        .iter()
        .any(|slot| slot.attestation_policy != *policy)
    {
        return Err(GraphError::ReleaseInvariant {
            detail: "release intent mixes artifact attestation policies".to_owned(),
        });
    }
    Ok(Some(ArtifactBuildPolicy {
        repository: policy.repository.clone(),
        workflow_path: policy.workflow_path().to_owned(),
        workflow_commit: policy.workflow_commit.clone(),
    }))
}

#[cfg(test)]
pub(crate) fn derive_release_inputs<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
    source: SourceIdentity,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<DerivedReleaseInputs, GraphError> {
    derive_release_inputs_with(
        workspace,
        decision,
        source,
        artifact_policy,
        GitRemoteRequirement::Required,
        diagnostics,
    )
}

/// The decision's packages, by release identity, and each package's release identities.
struct Selection<'w> {
    selected: BTreeMap<ReleasePackageId, (&'w callisto_model::Package, Version)>,
    package_ids: BTreeMap<callisto_model::PackageId, Vec<ReleasePackageId>>,
    /// The first selected identity of each package in manifest order: it carries the package's shared effects.
    owners: BTreeMap<callisto_model::PackageId, ReleasePackageId>,
}

type Owners = BTreeMap<callisto_model::PackageId, ReleasePackageId>;

/// The selected identities that own their package's shared effects: one tag, forge release and upload set per package.
fn owned<'a, 'w>(
    selected: &'a BTreeMap<ReleasePackageId, (&'w callisto_model::Package, Version)>,
    owners: &'a Owners,
) -> impl Iterator<Item = (&'a ReleasePackageId, &'a (&'w callisto_model::Package, Version))> {
    selected
        .iter()
        .filter(move |(id, (package, _))| owners.get(&package.id) == Some(*id))
}

/// The operations built so far, with the per-package indexes later stages read their prerequisites from.
#[derive(Default)]
struct Ops {
    operations: BTreeMap<ReleaseOperationId, ReleaseOperation>,
    prepared: BTreeMap<ReleaseOperationId, PreparedOperation>,
    index: OpIndex,
}

#[derive(Default)]
struct OpIndex {
    publishes_by_package: BTreeMap<ReleasePackageId, Vec<ReleaseOperationId>>,
    /// Owner registry publish -> its platform publishes, which must land first.
    platforms_by_publish: BTreeMap<ReleaseOperationId, Vec<ReleaseOperationId>>,
    tag_by_package: BTreeMap<ReleasePackageId, ReleaseOperationId>,
    forge_by_package: BTreeMap<ReleasePackageId, ReleaseOperationId>,
    /// Keyed by the product's id: a plugin-built asset must still gate the product's own forge-publish.
    uploads_by_package: BTreeMap<ReleasePackageId, Vec<ReleaseOperationId>>,
    /// Keyed by the product's id: the tag of each other package whose asset the product's release carries, which
    /// follows that package's registry publishes, so the announcement waits for them too.
    asset_owner_tags_by_package: BTreeMap<ReleasePackageId, BTreeSet<ReleaseOperationId>>,
}

impl OpIndex {
    /// The registry publishes a package's tag waits for: those of every release identity of the package, since a
    /// dual Cargo and npm owner has one physical tag but a publish per manifest.
    fn tag_prerequisites(&self, owners: &[ReleasePackageId]) -> Vec<ReleaseOperationId> {
        let publishes: BTreeSet<_> = owners
            .iter()
            .flat_map(|owner| self.publishes_by_package.get(owner).into_iter().flatten().cloned())
            .collect();
        publishes.into_iter().collect()
    }
}

fn derive_release_inputs_with<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
    source: SourceIdentity,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    remote: GitRemoteRequirement,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<DerivedReleaseInputs, GraphError> {
    // A preview needs no destination: `origin` is optional for it.
    if workspace.config.product_release.is_some()
        && remote == GitRemoteRequirement::Required
        && workspace.forge_repository_for(remote)?.is_none()
    {
        return Err(GraphError::ReleaseForgeRepositoryMissing);
    }
    let mut package_inputs = Vec::new();
    let Selection {
        selected,
        package_ids,
        owners,
    } = select_packages(workspace, decision)?;
    require_dependencies_selected(workspace, &selected, &package_ids)?;

    let git_remote = prepare_remote(workspace, &selected, artifact_policy, remote)?;

    let mut ops = Ops::default();
    build_publish_leaves(workspace, &selected, git_remote.as_ref(), &mut package_inputs, &mut ops)?;
    // Only the distributions a registry publish runs for wait or are waited for; the rest still tag and release.
    let published: BTreeMap<_, _> = selected
        .iter()
        .filter(|(id, _)| {
            ops.index
                .publishes_by_package
                .get(*id)
                .is_some_and(|ids| !ids.is_empty())
        })
        .map(|(id, (package, _))| (id.clone(), package.id.clone()))
        .collect();
    let publish_waits = PublishWaits::new(
        &published,
        &distribution_dependencies(workspace, &published, &package_ids),
    )?;
    link_publish_prerequisites(&selected, &publish_waits, &mut ops)?;
    add_tags(&selected, &package_ids, &owners, &source, &mut ops)?;
    add_forge_releases(workspace, &selected, &owners, &mut ops)?;
    let artifact_slots = add_artifact_uploads(workspace, &selected, &owners, artifact_policy, &mut ops, diagnostics)?;
    add_forge_publishes(&selected, &owners, &mut ops)?;

    Ok((
        ReleaseInputSnapshotV1::new(source, package_inputs)?,
        canonical_operation_order(ops.operations)?,
        ops.prepared,
        git_remote,
        artifact_slots,
    ))
}

fn select_packages<'w, R: CommandRunner, D: DependencyResolver>(
    workspace: &'w Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
) -> Result<Selection<'w>, GraphError> {
    let entries_by_id: HashMap<&ReleasePackageId, &callisto_model::ReleaseDecisionEntry> =
        decision.entries().iter().map(|entry| (&entry.package, entry)).collect();
    let mut selected = BTreeMap::new();
    let mut package_ids = BTreeMap::<callisto_model::PackageId, Vec<ReleasePackageId>>::new();
    let mut owners = Owners::new();
    for package in workspace.graph.packages() {
        let ids = crate::commands::release_decision::release_package_ids(&workspace.identity, package)?;
        if let Some(owner) = ids.iter().find(|id| entries_by_id.contains_key(id)) {
            owners.insert(package.id.clone(), owner.clone());
        }
        // Dedup: `release_package_ids` maps every canonical manifest, so two sharing an ecosystem would repeat an identity.
        for id in ids.into_iter().collect::<BTreeSet<_>>() {
            if let Some(entry) = entries_by_id.get(&id) {
                selected.insert(id.clone(), (package, entry.target_version.clone()));
                package_ids.entry(package.id.clone()).or_default().push(id);
            }
        }
    }
    for entry in decision.entries() {
        let id = &entry.package;
        if !selected.contains_key(id) {
            return Err(GraphError::ReleasePackageNotSelected { package: id.clone() });
        }
    }
    Ok(Selection {
        selected,
        package_ids,
        owners,
    })
}

fn prepare_remote<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    remote: GitRemoteRequirement,
) -> Result<Option<PreparedGitRemote>, GraphError> {
    let requires_git_remote = selected.values().any(|(package, _)| package.is_release_point());
    let git_remote = match (requires_git_remote, remote) {
        (false, _) => None,
        (true, GitRemoteRequirement::Required) => Some(workspace.origin()?.required()?),
        (true, GitRemoteRequirement::OptionalForPreview) => workspace.origin()?.preview(),
    };
    if let Some(policy) = artifact_policy {
        match git_remote.as_ref().and_then(|remote| remote.github_repository.as_ref()) {
            Some(remote) if remote != &policy.repository => {
                return Err(GraphError::ReleaseArtifactRepositoryMismatch {
                    configured: policy.repository.clone(),
                    remote: remote.clone(),
                });
            }
            Some(_) => {}
            // A preview has no effect to protect and `origin` is optional for it; the run itself still needs one.
            None if git_remote.is_none() && remote == GitRemoteRequirement::OptionalForPreview => {}
            None => {
                return Err(GraphError::ReleasePreconditionUnmet {
                    requirement: ReleasePreconditionRequirement::GitHubRemote,
                });
            }
        }
    }
    Ok(git_remote)
}

/// A prerelease publishes under the tag its first identifier names (`1.0.0-beta.2` -> `beta`), `next` when that is not a
/// plain word, and never `latest`; a stable version takes the registry default.
fn npm_dist_tag(version: &Version) -> Option<String> {
    if !version.is_prerelease() {
        return None;
    }
    let prerelease = version.render().split_once('-').map_or("", |(_, rest)| rest);
    let label: String = prerelease
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_ascii_lowercase();
    Some(if label.is_empty() || label == "latest" {
        "next".to_string()
    } else {
        label
    })
}

/// One registry publish per package target, with its platform publishes, and each package's input fingerprint.
fn build_publish_leaves<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    git_remote: Option<&PreparedGitRemote>,
    package_inputs: &mut Vec<ReleasePackageInputV1>,
    ops: &mut Ops,
) -> Result<(), GraphError> {
    let Ops {
        operations,
        prepared,
        index: OpIndex {
            publishes_by_package,
            platforms_by_publish,
            ..
        },
    } = ops;

    let mut workspace_owners = crate::workspace_owner::WorkspaceOwnerCache::default();
    let mut checked_npm_workspaces: HashSet<std::path::PathBuf> = HashSet::new();

    // First construct leaves so dependency prerequisites can refer only to
    // exact selected release identities, never PackageId's wildcard matcher.
    for (id, (package, version)) in selected {
        if crate::commands::snapshot::is_snapshot_version(version) {
            return Err(GraphError::ReleaseSelectionInvalid {
                package: id.clone(),
                reason: ReleaseSelectionInvalidReason::SnapshotVersion,
            });
        }
        let produces_tag = package.is_release_point();
        let fingerprint = package_fingerprint(
            workspace,
            id,
            package,
            version,
            produces_tag.then_some(git_remote).flatten(),
        )?;
        package_inputs.push(ReleasePackageInputV1 {
            package: id.clone(),
            fingerprint,
        });

        let mut publishes = Vec::new();
        for target in &package.publish_to {
            if target_publishes_distribution(target, id) {
                let binding = prepared_registry_binding(workspace, target, &package.id)?;
                let binding_id = RegistryBindingId::new(binding.key.as_str(), binding.identity.clone())?;
                let operation =
                    ReleaseOperation::registry_publish(id.clone(), version.clone(), binding_id.clone(), Vec::new())?;
                // The operation identity has only a registry key, so a second target for the same operation is rejected.
                if prepared.contains_key(operation.id()) {
                    return Err(GraphError::ReleaseSelectionInvalid {
                        package: id.clone(),
                        reason: ReleaseSelectionInvalidReason::DuplicateRegistryTarget,
                    });
                }
                let explicit_access = match target {
                    PublishTarget::Npm { access, .. } => *access,
                    _ => None,
                };
                let npm_tag = matches!(target, PublishTarget::Npm { .. })
                    .then(|| npm_dist_tag(version))
                    .flatten();
                if matches!(target, PublishTarget::Npm { .. }) {
                    let pkg_dir = package_dir(package)?;
                    let ws_dir = workspace_owners.npm_workspace_dir(&workspace.root, &pkg_dir)?;
                    if checked_npm_workspaces.insert(ws_dir.clone()) {
                        crate::commands::registry_argv::require_registry_npm_publish_honors(&workspace.root, &ws_dir)?;
                    }
                    let mut platform_ids = Vec::new();
                    for (name, manifest) in workspace.identity.attached_platforms(package) {
                        let directory = manifest.parent().unwrap_or(std::path::Path::new(""));
                        let plat_ws_dir = workspace_owners.npm_workspace_dir(&workspace.root, directory)?;
                        if checked_npm_workspaces.insert(plat_ws_dir.clone()) {
                            crate::commands::registry_argv::require_registry_npm_publish_honors(
                                &workspace.root,
                                &plat_ws_dir,
                            )?;
                        }
                        let platform = PlatformPackageV1::new(
                            ReleasePackageId::new(callisto_model::Ecosystem::Npm, name)?,
                            directory.to_string_lossy().replace('\\', "/"),
                        )?;
                        let platform_operation = ReleaseOperation::new(
                            callisto_model::ReleaseOperationId::platform_publish(
                                id.clone(),
                                version.clone(),
                                binding_id.clone(),
                                platform,
                            ),
                            Vec::new(),
                        )?;
                        prepared.insert(
                            platform_operation.id().clone(),
                            PreparedOperation::RegistryPublish(RegistryPublishOperation {
                                package_dir: directory.to_path_buf(),
                                package_name: name.to_string(),
                                version: version.clone(),
                                registry: prepared_registry_binding(workspace, target, &package.id)?,
                                npm_access: npm_default_access(name, explicit_access),
                                npm_tag: npm_tag.clone(),
                                by_directory: true,
                            }),
                        );
                        platform_ids.push(platform_operation.id().clone());
                        operations.insert(platform_operation.id().clone(), platform_operation);
                    }
                    platforms_by_publish.insert(operation.id().clone(), platform_ids);
                }
                prepared.insert(
                    operation.id().clone(),
                    PreparedOperation::RegistryPublish(RegistryPublishOperation {
                        package_dir: package_dir(package)?,
                        package_name: id.name().to_string(),
                        version: version.clone(),
                        registry: binding,
                        npm_access: matches!(target, PublishTarget::Npm { .. })
                            .then(|| npm_default_access(id.name(), explicit_access))
                            .flatten(),
                        npm_tag,
                        by_directory: false,
                    }),
                );
                publishes.push(operation.id().clone());
                operations.insert(operation.id().clone(), operation);
            }
        }
        publishes.sort();
        publishes_by_package.insert(id.clone(), publishes);
    }
    Ok(())
}

/// Whether `target` is the registry publish of the `distribution` (the one in its ecosystem).
fn target_publishes_distribution(target: &PublishTarget, distribution: &ReleasePackageId) -> bool {
    target.ecosystem() == Some(distribution.ecosystem())
}

/// Whether `package` runs a registry publish for `distribution`; publish construction and the selection check share it.
fn publishes_distribution(package: &callisto_model::Package, distribution: &ReleasePackageId) -> bool {
    package
        .publish_to
        .iter()
        .any(|target| target_publishes_distribution(target, distribution))
}

/// Every `(dependent, dependency, kind)` wait between published distributions.
fn distribution_dependencies<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    published: &BTreeMap<ReleasePackageId, callisto_model::PackageId>,
    package_ids: &BTreeMap<callisto_model::PackageId, Vec<ReleasePackageId>>,
) -> Vec<(ReleasePackageId, ReleasePackageId, DepKind)> {
    let mut edges = Vec::new();
    for (id, package) in published {
        for edge in workspace.graph.dependencies_of(package) {
            let dependency_ids = package_ids.get(&edge.to).map(Vec::as_slice).unwrap_or_default();
            for dependency in waited_distributions(id, edge, dependency_ids, |dependency| {
                published.contains_key(dependency)
            }) {
                edges.push((id.clone(), dependency.clone(), edge.kind));
            }
        }
    }
    edges
}

/// The distributions of a dependency that `dependent`'s publish must follow because of `edge`, among those `publishes`
/// accepts. Only the dependent's distribution in the declaring manifest's ecosystem has the edge, and it follows the
/// dependency's distribution in that ecosystem, so a Cargo dependent follows the crate, not the npm package, and an
/// unpublished crate orders nothing. No such distribution means the edge was resolved some other way: every published
/// one counts.
fn waited_distributions<'a>(
    dependent: &ReleasePackageId,
    edge: &callisto_model::DepEdge,
    dependency_ids: &'a [ReleasePackageId],
    publishes: impl Fn(&ReleasePackageId) -> bool,
) -> Vec<&'a ReleasePackageId> {
    let ecosystem = crate::cascade::manifest_ecosystem(&edge.from_manifest);
    if dependent.ecosystem() != ecosystem {
        return Vec::new();
    }
    let native = dependency_ids
        .iter()
        .any(|dependency| dependency.ecosystem() == ecosystem);
    dependency_ids
        .iter()
        .filter(|dependency| (!native || dependency.ecosystem() == ecosystem) && publishes(dependency))
        .collect()
}

/// Replaces each publish leaf with prerequisites from the publishes of the distributions it waits for.
fn link_publish_prerequisites(
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    publish_waits: &PublishWaits,
    ops: &mut Ops,
) -> Result<(), GraphError> {
    let Ops {
        operations,
        index: OpIndex {
            publishes_by_package,
            platforms_by_publish,
            ..
        },
        ..
    } = ops;

    for id in selected.keys() {
        let prerequisites: BTreeSet<_> = publish_waits
            .of(id)
            .flat_map(|dependency| publishes_by_package.get(dependency).into_iter().flatten().cloned())
            .collect();
        for publish_id in publishes_by_package.get(id).into_iter().flatten() {
            let operation = operations.get(publish_id).expect("publish operation was constructed");
            let mut prerequisites = prerequisites.clone();
            prerequisites.extend(platforms_by_publish.get(publish_id).into_iter().flatten().cloned());
            let replacement = ReleaseOperation::new(operation.id().clone(), prerequisites.into_iter().collect())?;
            operations.insert(publish_id.clone(), replacement);
        }
    }
    Ok(())
}

fn add_tags(
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    package_ids: &BTreeMap<callisto_model::PackageId, Vec<ReleasePackageId>>,
    owners: &Owners,
    source: &SourceIdentity,
    ops: &mut Ops,
) -> Result<(), GraphError> {
    let Ops {
        operations,
        prepared,
        index,
    } = ops;

    for (id, (package, version)) in owned(selected, owners) {
        if !package.is_release_point() {
            continue;
        }
        let tag = ReleaseOperation::tag(
            id.clone(),
            version.clone(),
            index.tag_prerequisites(
                package_ids
                    .get(&package.id)
                    .map_or(std::slice::from_ref(id), Vec::as_slice),
            ),
        )?;
        let tag_name = package
            .tag_template
            .clone()
            .unwrap_or_else(|| callisto_model::TagTemplate::default_for(&package.id))
            .render(version);
        let SourceIdentity::GitCommit { sha } = source;
        let target = sha.clone();
        prepared.insert(
            tag.id().clone(),
            PreparedOperation::Tag(TagOperation {
                annotation: format!("Release {tag_name}"),
                name: tag_name,
                target,
            }),
        );
        index.tag_by_package.insert(id.clone(), tag.id().clone());
        operations.insert(tag.id().clone(), tag);
    }
    Ok(())
}

fn add_forge_releases<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    owners: &Owners,
    ops: &mut Ops,
) -> Result<(), GraphError> {
    let Ops {
        operations,
        prepared,
        index: OpIndex {
            tag_by_package,
            forge_by_package,
            ..
        },
        ..
    } = ops;

    // Group changelogs by fixed group once instead of rescanning all packages per forge release.
    let mut changelogs_by_group: HashMap<
        &callisto_model::GroupName,
        Vec<(&callisto_model::PackageId, String, &std::path::Path)>,
    > = HashMap::new();
    for member in workspace.graph.packages() {
        if let Some(group) = workspace.config.groups.fixed_of.get(&member.id)
            && let Some(changelog) = member.changelog.as_deref()
        {
            changelogs_by_group.entry(group).or_default().push((
                &member.id,
                member.canonical_id().to_string(),
                changelog,
            ));
        }
    }

    for (id, (package, version)) in owned(selected, owners) {
        if package
            .publish_to
            .iter()
            .any(|target| matches!(target, PublishTarget::GitHubRelease))
        {
            let tag = tag_by_package.get(id).expect("release point has tag").clone();
            let operation = ReleaseOperation::forge_release(id.clone(), version.clone(), vec![tag])?;
            let tag = match prepared.get(operation.prerequisites().first().expect("forge release has tag")) {
                Some(PreparedOperation::Tag(prepared_tag)) => prepared_tag.name.clone(),
                _ => {
                    return Err(GraphError::ReleaseInvariant {
                        detail: format!(
                            "forge release `{:?}` prerequisite is not a prepared Tag operation",
                            operation.id()
                        ),
                    })
                }
            };
            let siblings: Vec<(String, &std::path::Path)> = workspace
                .config
                .groups
                .fixed_of
                .get(&package.id)
                .and_then(|group| changelogs_by_group.get(group))
                .into_iter()
                .flatten()
                .filter(|(member_id, _, _)| *member_id != &package.id)
                .map(|(_, name, path)| (name.clone(), *path))
                .collect();
            prepared.insert(
                operation.id().clone(),
                PreparedOperation::ForgeRelease(ForgeReleaseOperation {
                    tag,
                    prerelease: version.is_prerelease(),
                    notes: group_release_notes(&workspace.root, package.changelog.as_deref(), &siblings, version)?,
                }),
            );
            forge_by_package.insert(id.clone(), operation.id().clone());
            operations.insert(operation.id().clone(), operation);
        }
    }
    Ok(())
}

/// The artifact slots and their upload operations, with the uploads each product package's forge publish waits on.
fn add_artifact_uploads<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    owners: &Owners,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    ops: &mut Ops,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<ArtifactSlotId>, GraphError> {
    let Ops {
        operations,
        prepared,
        index:
            OpIndex {
                tag_by_package,
                forge_by_package,
                uploads_by_package,
                asset_owner_tags_by_package,
                ..
            },
    } = ops;

    let mut artifact_slots = Vec::new();
    if let Some(product) = &workspace.config.product_release {
        require_product_package_publishes_to_forge(workspace, &product.package)?;
        // Resolved through IdentityIndex, not `PackageId::matches`: a Bare
        // package id is not an ecosystem wildcard here -- a same-name
        // package in another ecosystem must never match the product/artifact selector.
        let matches_product =
            |package: &callisto_model::Package| workspace.identity.identifies(&product.package, &package.id);
        if !selected.values().any(|(package, _)| matches_product(package)) {
            // The product isn't in this release, so warn instead of leaving the artifact owner's asset unregistered.
            for artifact in &product.artifacts {
                if let Some((owner_id, _)) = owned(selected, owners)
                    .find(|(_, (pkg, _))| workspace.identity.identifies(&artifact.package, &pkg.id))
                {
                    diagnostics.push(unreleased_product_artifact_diagnostic(
                        &product.package,
                        artifact,
                        owner_id,
                    ));
                }
            }
        }
        for (id, (package, _)) in owned(selected, owners) {
            if !matches_product(package) {
                continue;
            }
            let forge = forge_by_package.get(id).ok_or_else(|| GraphError::ReleaseInvariant {
                detail: format!("product package `{id}` has no forge release operation"),
            })?;
            let (tag, prerelease) = match prepared.get(forge) {
                Some(PreparedOperation::ForgeRelease(prepared_forge)) => {
                    (prepared_forge.tag.clone(), prepared_forge.prerelease)
                }
                _ => {
                    return Err(GraphError::ReleaseInvariant {
                        detail: format!("product forge release `{forge:?}` is not prepared"),
                    })
                }
            };
            for artifact in &product.artifacts {
                // The slot names the package whose build produced the bytes, which
                // need not be the product -- a plugin can ship on the product's
                // release. Every slot still attaches to the product's one release.
                let (owner_id, owner_version) = owned(selected, owners)
                    .find(|(_, (pkg, _))| workspace.identity.identifies(&artifact.package, &pkg.id))
                    .map(|(candidate, (_, owner_version))| (candidate.clone(), owner_version.clone()))
                    .ok_or_else(|| GraphError::ReleaseArtifactOwnerNotReleased {
                        asset: artifact.asset_name.clone(),
                        package: artifact.package.to_string(),
                    })?;
                // A preview with no destination keeps the owner checks above but binds no slot.
                let Some(policy) = artifact_policy else {
                    diagnostics.push(unbound_product_artifact_diagnostic(&product.package, artifact));
                    continue;
                };
                let slot = ArtifactSlotId::new(
                    owner_id.clone(),
                    owner_version.clone(),
                    &artifact.target,
                    artifact.asset_name.clone(),
                    policy.repository.clone(),
                    policy.workflow_path.clone(),
                    policy.workflow_commit.clone(),
                )
                .map_err(|error| GraphError::ReleaseInvariant {
                    detail: format!("invalid configured artifact slot: {error}"),
                })?;
                let operation = ReleaseOperation::artifact_upload(slot.clone(), vec![forge.clone()])?;
                prepared.insert(
                    operation.id().clone(),
                    PreparedOperation::ArtifactUpload(ArtifactUploadOperation {
                        slot: slot.clone(),
                        tag: tag.clone(),
                        prerelease,
                    }),
                );
                // Keyed by the product's id: a plugin-built asset must still gate the product's own forge-publish.
                uploads_by_package
                    .entry(id.clone())
                    .or_default()
                    .push(operation.id().clone());
                if owner_id != *id
                    && let Some(owner_tag) = tag_by_package.get(&owner_id)
                {
                    asset_owner_tags_by_package
                        .entry(id.clone())
                        .or_default()
                        .insert(owner_tag.clone());
                }
                operations.insert(operation.id().clone(), operation);
                artifact_slots.push(slot);
            }
        }
    }
    Ok(artifact_slots)
}

fn add_forge_publishes(
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    owners: &Owners,
    ops: &mut Ops,
) -> Result<(), GraphError> {
    let Ops {
        operations,
        prepared,
        index:
            OpIndex {
                forge_by_package,
                uploads_by_package,
                asset_owner_tags_by_package,
                ..
            },
    } = ops;

    // Publishing is the last forge step: a GitHub Release is only complete
    // once every asset it carries has been uploaded to it as a draft.
    for (id, (_, version)) in owned(selected, owners) {
        let Some(forge) = forge_by_package.get(id) else {
            continue;
        };
        let mut prerequisites = vec![forge.clone()];
        prerequisites.extend(uploads_by_package.get(id).into_iter().flatten().cloned());
        prerequisites.extend(asset_owner_tags_by_package.get(id).into_iter().flatten().cloned());
        let operation = ReleaseOperation::forge_publish(id.clone(), version.clone(), prerequisites)?;
        let tag = match prepared.get(forge) {
            Some(PreparedOperation::ForgeRelease(prepared_forge)) => prepared_forge.tag.clone(),
            _ => {
                return Err(GraphError::ReleaseInvariant {
                    detail: format!("forge publish `{:?}` has no prepared draft release", operation.id()),
                })
            }
        };
        prepared.insert(
            operation.id().clone(),
            PreparedOperation::ForgePublish(ForgePublishOperation {
                tag,
                prerelease: version.is_prerelease(),
            }),
        );
        operations.insert(operation.id().clone(), operation);
    }
    Ok(())
}

/// Every unreleased, publishable workspace package a selected package reaches
/// through a runtime, optional, or peer edge must be selected with it, or the
/// selected package would publish pointing at a version that does not exist.
/// Standalone npm platform packages are one case of this.
fn require_dependencies_selected<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    selected: &BTreeMap<ReleasePackageId, (&callisto_model::Package, Version)>,
    package_ids: &BTreeMap<callisto_model::PackageId, Vec<ReleasePackageId>>,
) -> Result<(), GraphError> {
    let release_points: HashMap<&callisto_model::PackageId, &callisto_model::Package> = workspace
        .graph
        .packages()
        .filter(|candidate| candidate.is_release_point())
        .map(|candidate| (&candidate.id, candidate))
        .collect();
    let mut base_versions = None;
    for (id, (package, _)) in selected {
        if !publishes_distribution(package, id) {
            continue;
        }
        for edge in workspace.graph.dependencies_of(&package.id) {
            if !matches!(edge.kind, DepKind::Runtime | DepKind::Optional | DepKind::Peer)
                || package_ids.contains_key(&edge.to)
            {
                continue;
            }
            let Some(&dependency) = release_points.get(&edge.to) else {
                continue;
            };
            let dependency_ids =
                crate::commands::release_decision::release_package_ids(&workspace.identity, dependency)?;
            let published = |distribution: &ReleasePackageId| publishes_distribution(dependency, distribution);
            if waited_distributions(id, edge, &dependency_ids, published).is_empty() {
                continue;
            }
            if base_versions.is_none() {
                base_versions = Some(workspace.base_versions()?);
            }
            let tags = workspace.tags()?;
            let released = base_versions
                .as_ref()
                .and_then(|versions| versions.get(&dependency.id))
                .is_some_and(|current| version_is_tagged(tags, &dependency.id, current));
            if !released {
                let id = dependency_ids
                    .into_iter()
                    .next()
                    .ok_or_else(|| GraphError::ReleaseInvariant {
                        detail: format!("package `{}` has no release identity", dependency.id.display_name()),
                    })?;
                return Err(GraphError::ReleaseSelectionInvalid {
                    package: id,
                    reason: ReleaseSelectionInvalidReason::DependencyNotSelected,
                });
            }
        }
    }
    Ok(())
}

/// A configured product package must publish to github-release; otherwise derivation would silently yield zero
/// artifact slots. That it exists is checked when the workspace loads.
fn require_product_package_publishes_to_forge<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    product: &callisto_model::PackageId,
) -> Result<(), GraphError> {
    if workspace.graph.packages().any(|package| {
        workspace.identity.identifies(product, &package.id)
            && package.publish_to.contains(&PublishTarget::GitHubRelease)
    }) {
        return Ok(());
    }
    Err(crate::error::ConfigError::InvalidProductRelease {
        detail: format!("product-package `{product}` does not publish to github-release"),
    }
    .into())
}

/// Warns that `owner`'s asset has no release to attach to, since its product isn't selected for release.
fn unreleased_product_artifact_diagnostic(
    product: &callisto_model::PackageId,
    artifact: &crate::config::resolve::ProductArtifactConfig,
    owner: &ReleasePackageId,
) -> Diagnostic {
    Diagnostic {
        code: DiagnosticCode::ProductArtifactOwnerWithoutProduct,
        severity: DiagnosticSeverity::Warning,
        message: format!(
            "{owner} is selected but product `{product}` is not; its `{}` asset will not be uploaded",
            artifact.asset_name
        ),
        package: callisto_model::PackageId::parse(&owner.to_string()).ok(),
        path: None,
        escalated_by: None,
        governed_by: None,
    }
}

fn unbound_product_artifact_diagnostic(
    product: &callisto_model::PackageId,
    artifact: &crate::config::resolve::ProductArtifactConfig,
) -> Diagnostic {
    Diagnostic {
        code: DiagnosticCode::ArtifactWithoutForgeDestination,
        severity: DiagnosticSeverity::Warning,
        message: format!(
            "no forge destination (set `[release] forge-repository` or point origin at GitHub): the `{}` asset of product `{product}` is not bound and will not be uploaded",
            artifact.asset_name
        ),
        package: Some(product.clone()),
        path: None,
        escalated_by: None,
        governed_by: None,
    }
}

fn package_fingerprint<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    id: &ReleasePackageId,
    package: &callisto_model::Package,
    version: &Version,
    git_remote: Option<&PreparedGitRemote>,
) -> Result<SemanticInputDigest, GraphError> {
    let mut transcript = CanonicalTranscript::semantic_input_v1();
    transcript.push_str("package.id", &id.to_string());
    transcript.push_str("package.version", version.render());
    for manifest in &package.manifests {
        let path = workspace.root.join(&manifest.path);
        let bytes = std::fs::read(&path).map_err(|error| GraphError::ReleaseInputRead {
            path: manifest.path.clone(),
            message: error.to_string(),
        })?;
        transcript.push_str("manifest.path", &manifest.path.display().to_string());
        transcript.push_str("manifest.bytes", digest_bytes("manifest", &bytes).as_str());
        transcript.push_str("manifest.role", &manifest_role_text(&manifest.role));
        transcript.push_str("manifest.format", manifest.format.ecosystem().prefix());
    }
    transcript.push_str("package.trigger", release_trigger_text(package.release_trigger));
    transcript.push_str(
        "package.tag",
        &package
            .tag_template
            .as_ref()
            .map_or_else(|| "default".to_string(), |tag| tag.as_str()),
    );
    let npm_name = workspace
        .identity
        .native_name(&package.id, callisto_model::Ecosystem::Npm)
        .unwrap_or(package.id.name());
    for target in &package.publish_to {
        transcript.push_str(
            "package.target",
            target_fingerprint(workspace, &package.id, npm_name, target)?.as_str(),
        );
    }
    if let Some(remote) = git_remote {
        transcript.push_str("package.gitRemote", remote.identity.as_str());
    }
    Ok(SemanticInputDigest::from_transcript(&transcript))
}

pub(crate) fn package_dir(package: &callisto_model::Package) -> Result<std::path::PathBuf, GraphError> {
    package
        .key()
        .map(|key| key.as_path().to_path_buf())
        .ok_or_else(|| GraphError::ReleaseInvariant {
            detail: format!("selected release package `{}` has no canonical manifest", package.id),
        })
}

fn manifest_role_text(role: &callisto_model::ManifestRole) -> String {
    match role {
        callisto_model::ManifestRole::Canonical => "canonical".to_string(),
        callisto_model::ManifestRole::Platform { platform, arch, abi } => {
            format!("platform:{platform}:{arch}:{}", abi.as_deref().unwrap_or(""))
        }
    }
}

fn release_trigger_text(trigger: callisto_model::ReleaseTrigger) -> &'static str {
    match trigger {
        callisto_model::ReleaseTrigger::Changeset => "changeset",
        callisto_model::ReleaseTrigger::Auto => "auto",
    }
}

pub(crate) fn canonical_operation_order(
    mut operations: BTreeMap<ReleaseOperationId, ReleaseOperation>,
) -> Result<Vec<ReleaseOperation>, GraphError> {
    let order = callisto_model::canonical_operation_order(
        operations
            .iter()
            .map(|(id, operation)| (id.clone(), operation.prerequisites().to_vec())),
    )
    .map_err(|source| GraphError::ReleaseInvariant {
        detail: format!("the release operations do not form a valid DAG: {source}"),
    })?;
    order
        .iter()
        .map(|id| {
            operations.remove(id).ok_or_else(|| GraphError::ReleaseInvariant {
                detail: format!("the canonical order names an operation that was not planned: {id}"),
            })
        })
        .collect()
}

fn digest_bytes(tag: &str, bytes: &[u8]) -> SemanticInputDigest {
    let mut transcript = CanonicalTranscript::semantic_input_v1();
    transcript.push_bytes(tag, bytes);
    SemanticInputDigest::from_transcript(&transcript)
}

fn target_fingerprint<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    package: &callisto_model::PackageId,
    npm_name: &str,
    target: &PublishTarget,
) -> Result<SemanticInputDigest, GraphError> {
    let mut transcript = CanonicalTranscript::semantic_input_v1();
    // Single source of truth for the "kind" string, shared with
    // `PublishTarget::config_str`'s other diagnostic/config-parsing callers
    // instead of re-hardcoding these per-variant literals here too.
    transcript.push_str("target.kind", target.config_str());
    match target {
        PublishTarget::GitHubRelease | PublishTarget::None => {}
        PublishTarget::CratesIo | PublishTarget::CargoRegistry { .. } => {
            push_registry_binding(
                &mut transcript,
                prepared_registry_binding(workspace, target, package)?.identity,
            )?;
        }
        PublishTarget::Npm { access, .. } => {
            push_registry_binding(
                &mut transcript,
                prepared_registry_binding(workspace, target, package)?.identity,
            )?;
            transcript.push_str(
                "target.access",
                match npm_default_access(npm_name, *access) {
                    Some(callisto_model::NpmAccess::Public) => "public",
                    Some(callisto_model::NpmAccess::Restricted) => "restricted",
                    None => "default",
                },
            );
        }
        PublishTarget::Pypi { .. } => {
            push_registry_binding(
                &mut transcript,
                prepared_registry_binding(workspace, target, package)?.identity,
            )?;
        }
        #[allow(unreachable_patterns)]
        _ => {
            return Err(GraphError::UnsupportedRelease {
                feature: UnsupportedReleaseFeature::PublishTarget,
            })
        }
    }
    Ok(SemanticInputDigest::from_transcript(&transcript))
}

fn push_registry_binding(
    transcript: &mut CanonicalTranscript,
    fingerprint: RegistryBindingDigest,
) -> Result<(), GraphError> {
    transcript.push_str("target.registry", fingerprint.as_str());
    Ok(())
}

#[cfg(test)]
mod tests;
