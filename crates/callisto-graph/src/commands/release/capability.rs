//! The validated authorization capability and the staleness rules behind it.

use std::collections::BTreeMap;
use std::path::Path;

use callisto_model::vcs::access::{GitCommitTrustEvidence, GitHeadDisposition};
use callisto_model::{
    AbsentProof, ApplyPermit, CommandRunner, ExactEvidence, ExecutionTrustProfileV1, ProviderObservationV1,
    ReleaseDecisionV1, ReleaseIntentError, ReleaseIntentV1, ReleaseOperationId, SourceIdentity,
};

use crate::error::ReleasePreconditionRequirement;
use crate::{DependencyResolver, GraphError, ProjectLocator, Workspace};

use super::binding::{recheck_git_remote, PreparedGitRemote};
use super::derive::{
    artifact_policy_from_intent, derive_release_intent, derive_release_intent_with_prepared, ArtifactBuildPolicy,
    GitRemoteRequirement,
};
use super::provider::{
    provider_for, EffectAuthorization, PreparedOperation, ProviderContext, ProviderRequest, PublishRoute, PypiFileSets,
    ReleasePreflight, ReleaseProviderSet,
};
use super::release_artifacts::VerifiedArtifactManifest;
use super::StaleReason;

/// Graph-private inputs prepared from the same fresh observation as an intent.
/// Retaining them in the capability prevents a validated public intent being
/// paired with new inputs.
#[derive(Debug)]
pub(crate) struct PreparedReleaseInputs {
    pub(crate) root: std::path::PathBuf,
    pub(crate) source: SourceIdentity,
    trust: GitCommitTrustEvidence,
    git_remote: Option<PreparedGitRemote>,
    pub(crate) operations: BTreeMap<ReleaseOperationId, PreparedOperation>,
}

/// In-memory, non-transferable proof that an intent was rebuilt from a fresh
/// workspace observation. It is intentionally neither cloneable nor serializable.
pub struct ValidatedReleaseIntent<'a> {
    intent: ReleaseIntentV1,
    prepared: PreparedReleaseInputs,
    runner: &'a dyn CommandRunner,
    file_sets: PypiFileSets,
    route: PublishRoute,
}

impl std::fmt::Debug for ValidatedReleaseIntent<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ValidatedReleaseIntent")
            .field("intent", &self.intent)
            .finish_non_exhaustive()
    }
}

impl ValidatedReleaseIntent<'_> {
    pub fn intent(&self) -> &ReleaseIntentV1 {
        &self.intent
    }

    #[cfg(test)]
    pub(crate) fn prepared(&self) -> &PreparedReleaseInputs {
        &self.prepared
    }

    fn context(&self) -> ProviderContext<'_> {
        ProviderContext::new(&self.prepared.root, self.runner, self.prepared.git_remote.as_ref())
            .with_file_sets(&self.file_sets)
            .with_route(self.route)
    }

    /// Builds every Python publish of the intent into `outdir` and returns the packages built.
    ///
    /// This is the credential-free build job's work: the executing job later uploads these exact files.
    pub fn build_python_distributions(&self, outdir: &Path) -> Result<Vec<String>, GraphError> {
        let context = self.context();
        let mut built = Vec::new();
        for (id, prepared) in &self.prepared.operations {
            let PreparedOperation::RegistryPublish(operation) = prepared else {
                continue;
            };
            if id.package.ecosystem() != callisto_model::Ecosystem::Pypi {
                continue;
            }
            super::provider::build_python_into(&context, operation, outdir)?;
            built.push(operation.package_name.clone());
        }
        Ok(built)
    }

    /// Packs every npm publish of the intent into `outdir` and returns the packages packed.
    ///
    /// This is the credential-free pack job's work: the executing job later publishes these exact tarballs.
    pub fn pack_npm_tarballs(&self, outdir: &Path) -> Result<Vec<String>, GraphError> {
        let context = self.context();
        let mut packed = std::collections::BTreeSet::new();
        for (id, prepared) in &self.prepared.operations {
            let PreparedOperation::RegistryPublish(operation) = prepared else {
                continue;
            };
            let publishes_to_npm = match &id.role {
                callisto_model::ReleaseOperationRole::RegistryPublish { .. } => {
                    id.package.ecosystem() == callisto_model::Ecosystem::Npm
                }
                callisto_model::ReleaseOperationRole::PlatformPublish { .. } => true,
                callisto_model::ReleaseOperationRole::Tag
                | callisto_model::ReleaseOperationRole::ForgeRelease
                | callisto_model::ReleaseOperationRole::ArtifactUpload { .. }
                | callisto_model::ReleaseOperationRole::ForgePublish => false,
            };
            // One tarball per package version, even when it publishes to several registries.
            if publishes_to_npm
                && packed.insert((operation.package_name.clone(), operation.version.render().to_owned()))
            {
                super::provider::pack_npm_into(&context, operation, outdir)?;
            }
        }
        Ok(packed.into_iter().map(|(name, _)| name).collect())
    }

    /// Packages every crate of the intent with `cargo package --locked`, one call per owning Cargo workspace and run
    /// from that workspace's directory, and returns the crates packaged.
    ///
    /// This is the credential-free job's work: the executing job then publishes with `--no-verify`.
    pub fn package_cargo_crates(&self) -> Result<Vec<String>, GraphError> {
        let context = self.context();
        let mut workspaces: BTreeMap<std::path::PathBuf, std::collections::BTreeSet<String>> = BTreeMap::new();
        for (id, prepared) in &self.prepared.operations {
            let PreparedOperation::RegistryPublish(operation) = prepared else {
                continue;
            };
            let publishes_crate = matches!(id.role, callisto_model::ReleaseOperationRole::RegistryPublish { .. })
                && id.package.ecosystem() == callisto_model::Ecosystem::Cargo;
            if publishes_crate {
                let workspace =
                    crate::commands::registry_argv::cargo_workspace_dir(&self.prepared.root, &operation.package_dir)?;
                workspaces
                    .entry(workspace)
                    .or_default()
                    .insert(operation.package_name.clone());
            }
        }
        let mut packaged = Vec::new();
        for (workspace, crates) in workspaces {
            let crates: Vec<String> = crates.into_iter().collect();
            super::provider::package_cargo_workspace(&context, &workspace, &crates)?;
            packaged.extend(crates);
        }
        Ok(packaged)
    }

    fn prepared_operation(&self, id: &ReleaseOperationId) -> Result<&PreparedOperation, GraphError> {
        self.prepared
            .operations
            .get(id)
            .ok_or_else(|| GraphError::ReleaseInvariant {
                detail: format!("no prepared operation for `{id:?}`"),
            })
    }
}

/// The production provider set: every operation is routed to the adapter
/// prepared for it during fresh validation, so no caller-supplied path,
/// endpoint, tag, package name, or version can reach a provider.
impl ReleaseProviderSet for ValidatedReleaseIntent<'_> {
    fn intent(&self) -> &ReleaseIntentV1 {
        &self.intent
    }

    fn recheck_trust(&self) -> Result<(), GraphError> {
        let evidence =
            callisto_model::vcs::GitAccess::new(&self.prepared.root, self.runner).observe_git_commit_trust()?;
        if evidence != self.prepared.trust || source_from_trust(&evidence) != self.prepared.source {
            return Err(GraphError::ReleaseIntentStale {
                reason: StaleReason::trust_evidence_changed(),
            });
        }
        // An unreadable remote propagates as itself; only a readable, different remote is "stale".
        if let Some(expected) = self.prepared.git_remote.as_ref() {
            recheck_git_remote(&self.prepared.root, self.runner, expected)?;
        }
        Ok(())
    }

    fn preflight(
        &self,
        id: &ReleaseOperationId,
        artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<ReleasePreflight, GraphError> {
        let operation = self.prepared_operation(id)?;
        provider_for(operation).preflight(
            &self.context(),
            &ProviderRequest {
                id,
                operation,
                artifacts,
            },
        )
    }

    fn observe(
        &self,
        id: &ReleaseOperationId,
        artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<ProviderObservationV1, GraphError> {
        let operation = self.prepared_operation(id)?;
        provider_for(operation).observe(
            &self.context(),
            &ProviderRequest {
                id,
                operation,
                artifacts,
            },
        )
    }

    fn observe_within(
        &self,
        id: &ReleaseOperationId,
        artifacts: Option<&VerifiedArtifactManifest<'_>>,
        patience: std::time::Duration,
    ) -> Result<ProviderObservationV1, GraphError> {
        let operation = self.prepared_operation(id)?;
        provider_for(operation).observe(
            &self.context().with_patience(patience),
            &ProviderRequest {
                id,
                operation,
                artifacts,
            },
        )
    }

    fn publish(
        &self,
        permit: &ApplyPermit,
        proof: &AbsentProof,
        id: &ReleaseOperationId,
        artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<ExactEvidence, GraphError> {
        let operation = self.prepared_operation(id)?;
        provider_for(operation).publish(
            &self.context(),
            &ProviderRequest {
                id,
                operation,
                artifacts,
            },
            &EffectAuthorization { permit, proof },
        )
    }

    fn defers_confirmation(&self, id: &ReleaseOperationId) -> bool {
        let Ok(operation) = self.prepared_operation(id) else {
            return false;
        };
        provider_for(operation).defers_confirmation(&ProviderRequest {
            id,
            operation,
            artifacts: None,
        })
    }

    fn issue(
        &self,
        permit: &ApplyPermit,
        proof: &AbsentProof,
        id: &ReleaseOperationId,
        artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<(), GraphError> {
        let operation = self.prepared_operation(id)?;
        provider_for(operation).issue(
            &self.context(),
            &ProviderRequest {
                id,
                operation,
                artifacts,
            },
            &EffectAuthorization { permit, proof },
        )
    }

    fn confirmation_window(&self, id: &ReleaseOperationId) -> std::time::Duration {
        let Ok(operation) = self.prepared_operation(id) else {
            return std::time::Duration::ZERO;
        };
        provider_for(operation).confirmation_window(&ProviderRequest {
            id,
            operation,
            artifacts: None,
        })
    }
}

/// Builds a release intent from a fresh root-bound observation. With an `artifact_policy`, declared binary slots are
/// bound to the current coordinator workflow; callers recovering an old release source must pass the current
/// coordinator revision there, never substitute the source SHA.
///
/// Returns advisory diagnostics from derivation (e.g. an artifact owner selected without its product) alongside the
/// intent, for a caller to surface.
pub fn build_release_intent<L: ProjectLocator, R: CommandRunner>(
    root: &Path,
    locator: &L,
    runner: &R,
    decision: &ReleaseDecisionV1,
    trust_profile: ExecutionTrustProfileV1,
    artifact_policy: Option<&ArtifactBuildPolicy>,
) -> Result<(ReleaseIntentV1, Vec<callisto_model::Diagnostic>), GraphError> {
    let root = canonical_root(root)?;
    let workspace = Workspace::load(root.clone(), locator, runner)?;
    let source = observe_source(&workspace, trust_profile, ReleaseCheckout::Detached)?;
    let mut diagnostics = Vec::new();
    let intent = derive_release_intent_unmoved(
        &workspace,
        decision,
        source,
        Some(ReleaseCheckout::Detached),
        trust_profile,
        artifact_policy,
        GitRemoteRequirement::Required,
        &mut diagnostics,
    )?;
    Ok((intent, diagnostics))
}

/// The one derivation behind every release plan, CI and local: derive from `source`, then re-observe it.
///
/// A concurrent edit or checkout cannot be authorized merely because it happened after the first check. `recheck` is
/// the checkout to re-observe `source` under; `None` for a source taken without observation (a local preview).
#[allow(clippy::too_many_arguments)]
pub(super) fn derive_release_intent_unmoved<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
    source: SourceIdentity,
    recheck: Option<ReleaseCheckout>,
    trust_profile: ExecutionTrustProfileV1,
    artifact_policy: Option<&ArtifactBuildPolicy>,
    remote: GitRemoteRequirement,
    diagnostics: &mut Vec<callisto_model::Diagnostic>,
) -> Result<ReleaseIntentV1, GraphError> {
    refuse_a_crate_crates_io_would_reject(workspace, decision)?;
    let intent = derive_release_intent(
        workspace,
        decision,
        source.clone(),
        trust_profile,
        artifact_policy,
        remote,
        diagnostics,
    )?;
    if let Some(checkout) = recheck
        && observe_source(workspace, trust_profile, checkout)? != source
    {
        return Err(GraphError::ReleaseIntentStale {
            reason: StaleReason::source_identity_changed(),
        });
    }
    Ok(intent)
}

/// Refuses a first release to crates.io of a crate that lacks the metadata crates.io requires.
///
/// Cargo only warns about it locally; crates.io rejects the upload, which can land after other packages published.
fn refuse_a_crate_crates_io_would_reject<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
) -> Result<(), GraphError> {
    let tags = workspace.tags()?;
    let owners = crate::commands::release_decision::ReleaseOwners::of(workspace)?;
    for entry in decision.entries() {
        let Some(package) = owners.get(&entry.package) else {
            continue;
        };
        if entry.package.ecosystem() != callisto_model::Ecosystem::Cargo
            || !package.publish_to.contains(&callisto_model::PublishTarget::CratesIo)
            || tags.last_tag(&package.id).is_some()
        {
            continue;
        }
        let Some(manifest) = package
            .canonical_manifests()
            .find(|manifest| manifest.format == callisto_model::ManifestFormat::CargoToml)
            .map(|manifest| manifest.path.clone())
        else {
            continue;
        };
        let Some(text) = callisto_manifests::read_manifest_text(&workspace.root)(&manifest)? else {
            continue;
        };
        let document = callisto_manifests::parse_manifest(&manifest, &text)?;
        let root = callisto_manifests::enclosing_workspace_manifest(&workspace.root, &manifest, &document)?;
        let root_document = match root {
            Some(root) => callisto_manifests::read_manifest_text(&workspace.root)(&root)?
                .map(|text| callisto_manifests::parse_manifest(&root, &text))
                .transpose()?,
            None => None,
        };
        let missing = callisto_manifests::missing_crates_io_metadata(&document, root_document.as_ref());
        if !missing.is_empty() {
            return Err(GraphError::ReleaseMetadataMissing {
                package: entry.package.to_string(),
                missing: missing.join(" and "),
            });
        }
    }
    Ok(())
}

/// Re-observes root, config, package discovery, manifests, Git evidence, and
/// the exact operation DAG before creating an opaque authorization capability.
pub fn validate_release_intent<'a, L: ProjectLocator, R: CommandRunner>(
    root: &Path,
    locator: &L,
    runner: &'a R,
    received: ReleaseIntentV1,
) -> Result<ValidatedReleaseIntent<'a>, GraphError> {
    validate_intent(root, locator, runner, received, ReleaseCheckout::Detached)
}

/// [`validate_release_intent`] for a local `callisto release`, which may run on any branch.
pub fn validate_local_release_intent<'a, L: ProjectLocator, R: CommandRunner>(
    root: &Path,
    locator: &L,
    runner: &'a R,
    received: ReleaseIntentV1,
) -> Result<ValidatedReleaseIntent<'a>, GraphError> {
    validate_intent(root, locator, runner, received, ReleaseCheckout::AnyHead)
}

fn validate_intent<'a, L: ProjectLocator, R: CommandRunner>(
    root: &Path,
    locator: &L,
    runner: &'a R,
    received: ReleaseIntentV1,
    checkout: ReleaseCheckout,
) -> Result<ValidatedReleaseIntent<'a>, GraphError> {
    let root = canonical_root(root)?;
    let workspace = Workspace::load(root.clone(), locator, runner)?;
    let trust = observe_git_trust(&workspace, received.trust_profile(), checkout)?;
    let source = source_from_trust(&trust);
    let artifact_policy = artifact_policy_from_intent(&received)?;
    // This is an integrity re-derivation, not a fresh plan: any diagnostic it would
    // raise was already surfaced when `received` was first derived.
    let (expected, prepared) = derive_release_intent_with_prepared(
        &workspace,
        received.decision(),
        source.clone(),
        received.trust_profile(),
        artifact_policy.as_ref(),
        &mut Vec::new(),
    )?;
    let final_trust = observe_git_trust(&workspace, received.trust_profile(), checkout)?;
    if expected != received || final_trust != trust {
        return Err(GraphError::ReleaseIntentStale {
            reason: StaleReason::intent_differs_from_fresh_derivation(),
        });
    }

    Ok(ValidatedReleaseIntent {
        prepared: PreparedReleaseInputs {
            root,
            source,
            trust: final_trust,
            git_remote: prepared.git_remote,
            operations: prepared.operations,
        },
        intent: received,
        runner,
        file_sets: PypiFileSets::default(),
        route: match checkout {
            ReleaseCheckout::Detached => PublishRoute::Ci,
            ReleaseCheckout::AnyHead => PublishRoute::Local,
        },
    })
}

/// The longest an advisory observation waits between its own tries: one retry past a transient failure, no more.
const ADVISORY_OBSERVATION_PATIENCE: std::time::Duration = std::time::Duration::from_secs(1);

/// The most registry or remote observations in flight at once.
const OBSERVATION_WORKERS: usize = 8;

/// `work` over every item, results in item order. Observations are independent reads that spend their time waiting on a
/// registry or remote, so they run side by side instead of one after another.
pub(super) fn in_parallel<I: Sync, T: Send>(items: &[I], work: impl Fn(&I) -> T + Sync) -> Vec<T> {
    let workers = items.len().min(OBSERVATION_WORKERS);
    if workers <= 1 {
        return items.iter().map(work).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(item) = items.get(index) else {
                    break;
                };
                let value = work(item);
                done.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push((index, value));
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, value)| value).collect()
}

/// The packages in `among` with any operation of `prepared` that is not observed exactly satisfied.
///
/// Other packages' operations are not observed. An observation that fails counts as unsatisfied, so the run
/// itself reports it.
pub(crate) fn unsatisfied_packages(
    root: &Path,
    runner: &dyn CommandRunner,
    prepared: &super::derive::PreparedDerivation,
    among: &std::collections::BTreeSet<callisto_model::ReleasePackageId>,
) -> std::collections::BTreeSet<callisto_model::ReleasePackageId> {
    let context = ProviderContext::new(root, runner, prepared.git_remote.as_ref());
    let operations: Vec<_> = prepared
        .operations
        .iter()
        .filter(|(id, _)| among.contains(&id.package))
        .collect();
    let unsatisfied = in_parallel(&operations, |(id, operation)| {
        let observed = provider_for(operation).observe(
            &context,
            &ProviderRequest {
                id,
                operation,
                artifacts: None,
            },
        );
        !matches!(observed, Ok(ProviderObservationV1::Exact { .. }))
    });
    operations
        .into_iter()
        .zip(unsatisfied)
        .filter(|(_, unsatisfied)| *unsatisfied)
        .map(|((id, _), _)| id.package.clone())
        .collect()
}

/// The packages in `among` with a registry publish already observed exactly satisfied.
///
/// A registry that cannot be read is an error, never "not published": the caller decides whether to tag from this.
/// A conflicting registry state is left to the run, which stops on it before any effect.
pub(crate) fn published_packages(
    root: &Path,
    runner: &dyn CommandRunner,
    prepared: &super::derive::PreparedDerivation,
    among: &std::collections::BTreeSet<callisto_model::ReleasePackageId>,
) -> Result<std::collections::BTreeSet<callisto_model::ReleasePackageId>, GraphError> {
    let context = ProviderContext::new(root, runner, prepared.git_remote.as_ref());
    let publishes: Vec<_> = prepared
        .operations
        .iter()
        .filter(|(id, operation)| {
            among.contains(&id.package) && matches!(operation, PreparedOperation::RegistryPublish(_))
        })
        .collect();
    let observed = in_parallel(&publishes, |(id, operation)| {
        provider_for(operation).observe(
            &context,
            &ProviderRequest {
                id,
                operation,
                artifacts: None,
            },
        )
    });
    let mut published = std::collections::BTreeSet::new();
    for ((id, _), observed) in publishes.into_iter().zip(observed) {
        match observed? {
            ProviderObservationV1::Exact { .. } => {
                published.insert(id.package.clone());
            }
            ProviderObservationV1::Indeterminate { cause } => {
                return Err(GraphError::ReleaseProviderIndeterminate {
                    operation: Box::new(id.clone()),
                    cause,
                });
            }
            ProviderObservationV1::Absent | ProviderObservationV1::Conflict { .. } => {}
        }
    }
    Ok(published)
}

/// A published version whose registry entry names another project's repository.
pub(crate) struct TakenName {
    pub(crate) package: callisto_model::ReleasePackageId,
    pub(crate) version: String,
    pub(crate) registry_repository: String,
    pub(crate) origin: String,
}

/// A first release whose registry could not be asked whether another project already holds its version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UncheckedName {
    pub package: callisto_model::ReleasePackageId,
    pub version: String,
}

/// What the name check found among the registry publishes it was given.
#[derive(Default)]
pub(crate) struct NameCheck {
    pub(crate) taken: Vec<TakenName>,
    pub(crate) unchecked: Vec<UncheckedName>,
}

/// Of the registry publishes of `among`, those whose version the registry already holds under a repository other than
/// this one, and those whose registry could not be observed. An unreadable or unrecorded repository proves nothing, so
/// it is not reported.
pub(crate) fn names_taken_by_other_projects(
    root: &Path,
    runner: &dyn CommandRunner,
    prepared: &super::derive::PreparedDerivation,
    among: &std::collections::BTreeSet<callisto_model::ReleasePackageId>,
) -> Result<NameCheck, GraphError> {
    // Advisory: a registry that does not answer promptly leaves the check unable to tell, so it does not wait out the
    // full retry schedule that the checks a release depends on use.
    let context =
        ProviderContext::new(root, runner, prepared.git_remote.as_ref()).with_patience(ADVISORY_OBSERVATION_PATIENCE);
    let Some(origin) = context.origin_destinations() else {
        return Ok(NameCheck::default());
    };
    let publishes: Vec<_> = prepared
        .operations
        .iter()
        .filter(|(id, operation)| {
            among.contains(&id.package) && matches!(operation, PreparedOperation::RegistryPublish(_))
        })
        .collect();
    let found = in_parallel(
        &publishes,
        |(id, operation)| -> Result<Option<NameFinding>, GraphError> {
            let PreparedOperation::RegistryPublish(publish) = operation else {
                return Ok(None);
            };
            let observed = provider_for(operation).observe(
                &context,
                &ProviderRequest {
                    id,
                    operation,
                    artifacts: None,
                },
            );
            match observed {
                Ok(ProviderObservationV1::Exact { .. }) => {}
                Ok(ProviderObservationV1::Absent | ProviderObservationV1::Conflict { .. }) => return Ok(None),
                // A registry that cannot be reached, or a tool that is missing, leaves this check unable to tell.
                Ok(ProviderObservationV1::Indeterminate { .. }) | Err(_) => {
                    return Ok(Some(NameFinding::Unchecked(UncheckedName {
                        package: id.package.clone(),
                        version: publish.version.render().to_string(),
                    })))
                }
            }
            let recorded = super::provider::registry::recorded_repository(&context, id.package.ecosystem(), publish);
            Ok(
                super::provider::repository::differing_repositories(recorded.as_deref(), origin).map(
                    |(registry_repository, origin)| {
                        NameFinding::Taken(TakenName {
                            package: id.package.clone(),
                            version: publish.version.render().to_string(),
                            registry_repository,
                            origin,
                        })
                    },
                ),
            )
        },
    );
    let mut check = NameCheck::default();
    for found in found {
        match found? {
            Some(NameFinding::Taken(taken)) => check.taken.push(taken),
            Some(NameFinding::Unchecked(unchecked)) => check.unchecked.push(unchecked),
            None => {}
        }
    }
    Ok(check)
}

enum NameFinding {
    Taken(TakenName),
    Unchecked(UncheckedName),
}

pub(crate) fn canonical_root(root: &Path) -> Result<std::path::PathBuf, GraphError> {
    dunce::canonicalize(root).map_err(|error| GraphError::ReleaseInputRead {
        path: root.to_path_buf(),
        message: error.to_string(),
    })
}

/// Which checkout a release may run from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReleaseCheckout {
    /// The exact detached commit a CI intent is planned and executed from.
    Detached,
    /// A local checkout on any branch; the source is HEAD's commit.
    AnyHead,
}

pub(crate) fn observe_source<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    trust_profile: ExecutionTrustProfileV1,
    checkout: ReleaseCheckout,
) -> Result<SourceIdentity, GraphError> {
    Ok(source_from_trust(&observe_git_trust(
        workspace,
        trust_profile,
        checkout,
    )?))
}

fn observe_git_trust<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    trust_profile: ExecutionTrustProfileV1,
    checkout: ReleaseCheckout,
) -> Result<GitCommitTrustEvidence, GraphError> {
    if !matches!(trust_profile, ExecutionTrustProfileV1::GitCommit) {
        return Err(ReleaseIntentError::UnsupportedTrustProfile.into());
    }
    let evidence = workspace.git_access().observe_git_commit_trust()?;
    if evidence.canonical_root() != workspace.root {
        return Err(GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::CanonicalRootMatchesWorkspace,
        });
    }
    if checkout == ReleaseCheckout::Detached && evidence.head_disposition() != GitHeadDisposition::Detached {
        return Err(GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::DetachedHead,
        });
    }
    Ok(evidence)
}

fn source_from_trust(evidence: &GitCommitTrustEvidence) -> SourceIdentity {
    SourceIdentity::GitCommit {
        sha: evidence.head().clone(),
    }
}

#[cfg(test)]
mod tests;
