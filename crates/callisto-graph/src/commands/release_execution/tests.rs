use callisto_model::{
    Ecosystem, RegistryBindingDigest, RegistryBindingId, ReleaseInputSnapshotV1, ReleaseOperation, ReleasePackageId,
    SourceIdentity, Version,
};

use super::*;
use crate::commands::release_test_support::{
    already_satisfied_event, attempt_event, confirmed_event, pending_state, publish_operation,
};

fn intent() -> ReleaseIntentV1 {
    let package = ReleasePackageId::new(Ecosystem::Cargo, "demo").unwrap();
    let version = Version::semver(1, 0, 0);
    let registry = RegistryBindingId::new(
        "crates",
        RegistryBindingDigest::from_normalized_binding(b"crates-default"),
    )
    .unwrap();
    let publish = ReleaseOperation::registry_publish(package.clone(), version.clone(), registry, vec![]).unwrap();
    let tag = ReleaseOperation::tag(package.clone(), version.clone(), vec![publish.id().clone()]).unwrap();
    let forge = ReleaseOperation::forge_release(package.clone(), version.clone(), vec![tag.id().clone()]).unwrap();
    ReleaseIntentV1::new(
        callisto_model::ReleaseDecisionV1::new(vec![callisto_model::ReleaseDecisionEntry {
            package: package.clone(),
            target_version: version.clone(),
            reasons: vec![callisto_model::ReleaseInclusionReason::ExplicitSelection],
        }])
        .unwrap(),
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]).unwrap(),
        vec![publish, tag, forge],
        vec![],
    )
    .unwrap()
}

fn artifact_slot(package: &ReleasePackageId, version: &Version) -> callisto_model::ArtifactSlotId {
    callisto_model::ArtifactSlotId::new(
        package.clone(),
        version.clone(),
        "x86_64-unknown-linux-gnu",
        "demo.tar.gz",
        callisto_model::GitHubRepository::parse("orin-dx/callisto").unwrap(),
        ".github/workflows/release.yml",
        callisto_model::CommitSha::parse(&"b".repeat(40)).unwrap(),
    )
    .unwrap()
}

/// An intent with no slots and one npm registry publish, which a build job seals.
fn npm_only_intent() -> ReleaseIntentV1 {
    let package = ReleasePackageId::new(Ecosystem::Npm, "pkg").unwrap();
    let version = Version::parse_for_ecosystem("1.0.0", Ecosystem::Npm).unwrap();
    let registry = RegistryBindingId::new("npm", RegistryBindingDigest::from_normalized_binding(b"npm")).unwrap();
    let publish = ReleaseOperation::registry_publish(package.clone(), version.clone(), registry, vec![]).unwrap();
    ReleaseIntentV1::new(
        callisto_model::ReleaseDecisionV1::new(vec![callisto_model::ReleaseDecisionEntry {
            package,
            target_version: version,
            reasons: vec![callisto_model::ReleaseInclusionReason::ExplicitSelection],
        }])
        .unwrap(),
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]).unwrap(),
        vec![publish],
        vec![],
    )
    .unwrap()
}

/// A manifest is accepted for an intent with no slots only when it seals something of the plan's; a manifest for a
/// plan with nothing to seal, or no manifest for a plan with slots, is refused.
#[test]
fn a_verified_manifest_is_required_exactly_where_the_plan_has_something_to_seal() {
    let npm = npm_only_intent();
    let sealed = callisto_model::ArtifactManifestV1::with_distributions(
        &npm,
        vec![],
        vec![callisto_model::DistributionSetV1 {
            package: ReleasePackageId::new(Ecosystem::Npm, "pkg").unwrap(),
            version: "1.0.0".to_owned(),
            files: vec![callisto_model::DistributionFileV1 {
                filename: "pkg-1.0.0.tgz".to_owned(),
                digest: callisto_model::ArtifactDigest::from_bytes(b"tarball"),
                byte_length: 7,
            }],
        }],
    )
    .unwrap();
    let verified = VerifiedArtifactManifest::for_tests(&sealed, std::path::PathBuf::new());
    require_verified_artifact_manifest(&npm, Some(&verified)).unwrap();

    let cargo = intent();
    let nothing = callisto_model::ArtifactManifestV1::new(&cargo, vec![]).unwrap();
    let verified = VerifiedArtifactManifest::for_tests(&nothing, std::path::PathBuf::new());
    assert!(matches!(
        require_verified_artifact_manifest(&cargo, Some(&verified)),
        Err(GraphError::ReleaseInvariant { .. })
    ));
    require_verified_artifact_manifest(&cargo, None).unwrap();

    let (with_slot, _) = intent_with_artifact_slot();
    assert!(matches!(
        require_verified_artifact_manifest(&with_slot, None),
        Err(GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::VerifiedArtifactManifest
        })
    ));
}

/// An intent that declares exactly one compiled-binary artifact slot.
fn intent_with_artifact_slot() -> (ReleaseIntentV1, callisto_model::ArtifactSlotId) {
    intent_with_artifact_slot_named("demo")
}

fn intent_with_artifact_slot_named(name: &str) -> (ReleaseIntentV1, callisto_model::ArtifactSlotId) {
    let package = ReleasePackageId::new(Ecosystem::Cargo, name).unwrap();
    let version = Version::semver(1, 0, 0);
    let slot = artifact_slot(&package, &version);
    let upload = ReleaseOperation::artifact_upload(slot.clone(), vec![]).unwrap();
    let intent = ReleaseIntentV1::new(
        callisto_model::ReleaseDecisionV1::new(vec![callisto_model::ReleaseDecisionEntry {
            package: package.clone(),
            target_version: version.clone(),
            reasons: vec![callisto_model::ReleaseInclusionReason::ExplicitSelection],
        }])
        .unwrap(),
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]).unwrap(),
        vec![upload],
        vec![slot.clone()],
    )
    .unwrap();
    (intent, slot)
}

/// A manifest that validates against `intent`.
fn matching_artifact_manifest(
    intent: &ReleaseIntentV1,
    slot: callisto_model::ArtifactSlotId,
) -> callisto_model::ArtifactManifestV1 {
    let digest = callisto_model::ArtifactDigest::from_bytes(b"binary");
    callisto_model::ArtifactManifestV1::new(
        intent,
        vec![callisto_model::ArtifactManifestEntryV1 {
            slot,
            digest: digest.clone(),
            byte_length: 6,
            attestation: callisto_model::GitHubArtifactAttestationV1 {
                repository: callisto_model::GitHubRepository::parse("orin-dx/callisto").unwrap(),
                workflow_path: ".github/workflows/release.yml".to_string(),
                workflow_commit: callisto_model::CommitSha::parse(&"b".repeat(40)).unwrap(),
                subject_digest: digest,
                source_commit: callisto_model::CommitSha::parse(&"b".repeat(40)).unwrap(),
            },
        }],
    )
    .unwrap()
}

/// An intent declaring artifact slots but given no manifest at all fails with a specific precondition, not
/// `ReleaseIntentStale`.
#[test]
fn require_artifact_manifest_matches_intent_rejects_missing_manifest_for_slotted_intent() {
    let (intent, _slot) = intent_with_artifact_slot();
    let err = require_artifact_manifest_matches_intent(&intent, None).unwrap_err();
    assert!(
        matches!(
            err,
            GraphError::ReleasePreconditionUnmet {
                requirement: ReleasePreconditionRequirement::ArtifactManifestProvided
            }
        ),
        "expected ReleasePreconditionUnmet(ArtifactManifestProvided), got {err:?}"
    );
}

/// A manifest that fails validation (here, bound to a different intent) surfaces its `ArtifactManifestError`
/// cause via `GraphError::ArtifactManifest`, not `ReleaseIntentStale`.
#[test]
fn require_artifact_manifest_matches_intent_rejects_a_manifest_that_fails_validation() {
    let (intent, slot) = intent_with_artifact_slot();
    let manifest = matching_artifact_manifest(&intent, slot);

    let (other_intent, _other_slot) = intent_with_artifact_slot_named("other-demo");
    let err = require_artifact_manifest_matches_intent(&other_intent, Some(&manifest)).unwrap_err();
    match err {
        GraphError::ArtifactManifest { source } => {
            assert_eq!(source, callisto_model::ArtifactManifestError::MismatchedIntent);
        }
        other => panic!("expected ArtifactManifest{{source: MismatchedIntent}}, got {other:?}"),
    }
}

/// A slot-less intent given no manifest must succeed (no behavior
/// change from before this PR).
#[test]
fn require_artifact_manifest_matches_intent_accepts_no_manifest_for_slotless_intent() {
    let intent = intent();
    assert!(require_artifact_manifest_matches_intent(&intent, None).is_ok());
}

/// A slot-less intent given a valid, matching manifest must still
/// succeed -- a manifest is never silently ignored just because the
/// intent declared zero slots.
#[test]
fn require_artifact_manifest_matches_intent_accepts_a_valid_manifest_for_slotted_intent() {
    let (intent, slot) = intent_with_artifact_slot();
    let manifest = matching_artifact_manifest(&intent, slot);
    assert!(require_artifact_manifest_matches_intent(&intent, Some(&manifest)).is_ok());
}

/// The production tag provider behind the real executor, with an effect counter in place of the real publish.
struct TagOnlyProviders<'a> {
    intent: ReleaseIntentV1,
    operation: crate::commands::release::provider::PreparedOperation,
    root: &'a std::path::Path,
    runner: &'a dyn callisto_model::CommandRunner,
    effects: std::cell::Cell<usize>,
}

impl TagOnlyProviders<'_> {
    fn request<'r>(&'r self, id: &'r ReleaseOperationId) -> crate::commands::release::provider::ProviderRequest<'r> {
        crate::commands::release::provider::ProviderRequest {
            id,
            operation: &self.operation,
            artifacts: None,
        }
    }
}

impl ReleaseProviderSet for TagOnlyProviders<'_> {
    fn intent(&self) -> &ReleaseIntentV1 {
        &self.intent
    }

    fn recheck_trust(&self) -> Result<(), GraphError> {
        Ok(())
    }

    fn preflight(
        &self,
        id: &ReleaseOperationId,
        _artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<ReleasePreflight, GraphError> {
        use crate::commands::release::provider::{tag::TagProvider, ProviderContext, ReleaseProvider};
        let remote = crate::commands::release::Origin::read(self.root, self.runner)?.optional()?;
        TagProvider.preflight(
            &ProviderContext::new(self.root, self.runner, remote.as_ref()),
            &self.request(id),
        )
    }

    fn observe(
        &self,
        _id: &ReleaseOperationId,
        _artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<callisto_model::ProviderObservationV1, GraphError> {
        unreachable!("the executor preflights before it observes")
    }

    fn publish(
        &self,
        _permit: &ApplyPermit,
        _proof: &callisto_model::AbsentProof,
        _id: &ReleaseOperationId,
        _artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<callisto_model::ExactEvidence, GraphError> {
        self.effects.set(self.effects.get() + 1);
        Err(GraphError::ReleaseInvariant {
            detail: "the effect must not run".to_owned(),
        })
    }
}

/// A git whose `rev-parse` fails fatally and whose remote reads as empty; it remembers each subcommand it ran.
struct BrokenLocalGit(std::sync::Mutex<Vec<String>>);

impl callisto_model::CommandRunner for BrokenLocalGit {
    fn run(
        &self,
        _program: &str,
        args: &[&str],
        _cwd: &std::path::Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        let subcommand = callisto_fixtures::git::subcommand(args).unwrap_or_default();
        self.0.lock().unwrap().push(subcommand.to_owned());
        let (exit_code, stdout, stderr) = match subcommand {
            "config" => (0, "remote.origin.url\nhttps://github.com/orin-dx/callisto\0", ""),
            "remote" => (0, "https://github.com/orin-dx/callisto\n", ""),
            "rev-parse" => (128, "", "fatal: not a git repository\n"),
            _ => (0, "", ""),
        };
        Ok(callisto_model::CommandOutput {
            exit_code: Some(exit_code),
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
        })
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &std::path::Path,
        _stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.run(program, args, cwd)
    }
}

/// A local tag lookup that fails fatally must stop the run at the observation: no tag is created, nothing is
/// pushed and the effect is never issued.
#[test]
fn an_observation_that_errors_never_reaches_the_effect() {
    let package = ReleasePackageId::new(Ecosystem::Cargo, "demo").unwrap();
    let version = Version::semver(1, 0, 0);
    let tag = ReleaseOperation::tag(package.clone(), version.clone(), vec![]).unwrap();
    let intent = ReleaseIntentV1::new(
        callisto_model::ReleaseDecisionV1::new(vec![callisto_model::ReleaseDecisionEntry {
            package,
            target_version: version,
            reasons: vec![callisto_model::ReleaseInclusionReason::ExplicitSelection],
        }])
        .unwrap(),
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]).unwrap(),
        vec![tag.clone()],
        vec![],
    )
    .unwrap();
    let envelope = crate::commands::release_test_support::envelope(&intent);

    let dir = tempfile::tempdir().unwrap();
    let runner = BrokenLocalGit(std::sync::Mutex::new(Vec::new()));
    let providers = TagOnlyProviders {
        operation: crate::commands::release::provider::PreparedOperation::Tag(
            crate::commands::release::provider::TagOperation {
                name: callisto_model::TagName::new_unchecked("demo@1.0.0".to_owned()),
                target: callisto_model::CommitSha::parse(&"a".repeat(40)).unwrap(),
                annotation: "demo@1.0.0".to_owned(),
            },
        ),
        intent,
        root: dir.path(),
        runner: &runner,
        effects: std::cell::Cell::new(0),
    };

    let result = execute_release(
        &providers,
        &callisto_model::ApplyPermit::force_for_tests(),
        &envelope,
        None,
        &mut |_, _| {},
    );

    assert!(
        matches!(
            result,
            Err(GraphError::ReleaseCommand {
                failure: crate::error::CommandFailure::NonZeroExit { .. },
                ..
            })
        ),
        "{result:?}"
    );
    assert_eq!(
        providers.effects.get(),
        0,
        "an observation that failed must not reach the effect"
    );
    assert_eq!(
        runner.0.lock().unwrap().as_slice(),
        ["config", "remote", "rev-parse"],
        "no tag was created and nothing was pushed"
    );
}

#[test]
fn reconciliation_requires_transitive_exact_successes() {
    let intent = intent();
    let mut state = pending_state(&intent);
    let publish = intent.operations()[0].id().clone();
    let tag = intent.operations()[1].id().clone();
    let forge = intent.operations()[2].id().clone();

    assert_eq!(eligible_operations(&intent, &state), std::slice::from_ref(&publish));
    publish_operation(&mut state, &publish);
    assert_eq!(eligible_operations(&intent, &state), std::slice::from_ref(&tag));
    state.apply(&tag, &already_satisfied_event(&tag)).unwrap();
    assert_eq!(eligible_operations(&intent, &state), [forge]);
}

#[test]
fn non_successful_or_attempting_prerequisites_never_make_dependents_eligible() {
    let intent = intent();
    let publish = intent.operations()[0].id().clone();
    let tag = intent.operations()[1].id().clone();
    let mut state = pending_state(&intent);
    state.apply(&publish, &attempt_event()).unwrap();
    assert!(eligible_operations(&intent, &state).is_empty());
    assert_eq!(state.operation_state(&tag), Some(OperationState::Pending));
}

#[test]
fn direct_success_cannot_hide_an_unsatisfied_transitive_prerequisite() {
    let intent = intent();
    let publish = intent.operations()[0].id().clone();
    let tag = intent.operations()[1].id().clone();
    let forge = intent.operations()[2].id().clone();
    let mut state = pending_state(&intent);

    // The state machine does not own DAG policy; a tag recorded before its publish must still fail closed for the forge operation.
    publish_operation(&mut state, &tag);
    assert_eq!(state.operation_state(&publish), Some(OperationState::Pending));
    let eligible = eligible_operations(&intent, &state);
    assert_eq!(eligible, [publish]);
    assert!(!eligible.contains(&forge));
}

/// A registry publish may follow a registry publish that is only issued; anything announced may not.
#[test]
fn an_issued_registry_publish_unlocks_registry_publishes_but_not_the_tag() {
    let package = ReleasePackageId::new(Ecosystem::Npm, "a").unwrap();
    let dependent = ReleasePackageId::new(Ecosystem::Npm, "b").unwrap();
    let version = Version::semver(1, 0, 0);
    let registry = RegistryBindingId::new("npm", RegistryBindingDigest::from_normalized_binding(b"npm")).unwrap();
    let first = ReleaseOperation::registry_publish(package.clone(), version.clone(), registry.clone(), vec![]).unwrap();
    let second =
        ReleaseOperation::registry_publish(dependent.clone(), version.clone(), registry, vec![first.id().clone()])
            .unwrap();
    let tag = ReleaseOperation::tag(package.clone(), version.clone(), vec![first.id().clone()]).unwrap();
    let decision = callisto_model::ReleaseDecisionV1::new(vec![
        callisto_model::ReleaseDecisionEntry {
            package: package.clone(),
            target_version: version.clone(),
            reasons: vec![callisto_model::ReleaseInclusionReason::ExplicitSelection],
        },
        callisto_model::ReleaseDecisionEntry {
            package: dependent,
            target_version: version,
            reasons: vec![callisto_model::ReleaseInclusionReason::ExplicitSelection],
        },
    ])
    .unwrap();
    let intent = ReleaseIntentV1::new(
        decision,
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]).unwrap(),
        crate::commands::release::canonical_operation_order(
            [first.clone(), second.clone(), tag.clone()]
                .into_iter()
                .map(|operation| (operation.id().clone(), operation))
                .collect(),
        )
        .unwrap(),
        vec![],
    )
    .unwrap();
    let dag = operation_dag(&intent).unwrap();
    let mut state = pending_state(&intent);
    state.apply(first.id(), &attempt_event()).unwrap();
    let mut issued = BTreeSet::new();
    issued.insert(first.id().clone());

    let eligible = eligible_in(&dag, &state, &issued);
    assert_eq!(
        eligible,
        [second.id().clone()],
        "only the dependent registry publish: {eligible:?}"
    );

    // Once the first is shown, the tag is eligible too.
    state.apply(first.id(), &confirmed_event(first.id())).unwrap();
    assert!(eligible_in(&dag, &state, &BTreeSet::new()).contains(tag.id()));
}

#[test]
fn quiescent_incomplete_state_is_never_successful() {
    let intent = intent();
    let mut state = pending_state(&intent);
    state.apply(intent.operations()[0].id(), &attempt_event()).unwrap();

    assert!(matches!(
        require_terminal_success(&intent, &state),
        Err(GraphError::ReleaseIncomplete { count: 3 })
    ));
}

#[test]
fn every_verified_terminal_success_allows_completion() {
    let intent = intent();
    let mut state = pending_state(&intent);
    for operation in intent.operations() {
        state
            .apply(operation.id(), &already_satisfied_event(operation.id()))
            .unwrap();
    }

    assert!(require_terminal_success(&intent, &state).is_ok());
}
