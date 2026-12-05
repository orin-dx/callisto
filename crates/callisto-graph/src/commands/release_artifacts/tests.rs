use std::{collections::VecDeque, fs, path::Path};

use callisto_model::{
    ArtifactDigest, ArtifactManifestEntryV1, ArtifactSlotId, CommandError, CommandOutput, Ecosystem,
    GitHubArtifactAttestationV1, GitHubRepository, ReleaseIntentV1, ReleasePackageId, Version, VersionGrammar,
};
use tempfile::tempdir;

use super::*;

#[derive(Default)]
struct RecordingRunner {
    calls: std::sync::Mutex<Vec<(String, Vec<String>)>>,
    outputs: std::sync::Mutex<VecDeque<Result<CommandOutput, CommandError>>>,
}

impl CommandRunner for RecordingRunner {
    fn run(&self, program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        self.calls
            .lock()
            .unwrap()
            .push((program.to_owned(), args.iter().map(|arg| (*arg).to_owned()).collect()));
        self.outputs.lock().unwrap().pop_front().unwrap_or(Ok(CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        }))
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

fn intent_with_slot(slot: ArtifactSlotId) -> ReleaseIntentV1 {
    use callisto_model::{
        ExecutionTrustProfileV1, ReleaseDecisionEntry, ReleaseDecisionV1, ReleaseInclusionReason,
        ReleaseInputSnapshotV1, ReleaseOperation, SourceIdentity,
    };
    let source = callisto_model::CommitSha::parse("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();
    let snapshot = ReleaseInputSnapshotV1::new(SourceIdentity::GitCommit { sha: source.clone() }, vec![]).unwrap();
    let decision = ReleaseDecisionV1::new(vec![ReleaseDecisionEntry {
        package: slot.package().clone(),
        target_version: slot.version().clone(),
        reasons: vec![ReleaseInclusionReason::ExplicitSelection],
    }])
    .unwrap();
    let operation = ReleaseOperation::artifact_upload(slot.clone(), vec![]).unwrap();
    ReleaseIntentV1::new(
        decision,
        snapshot,
        ExecutionTrustProfileV1::GitCommit,
        vec![operation],
        vec![slot],
    )
    .unwrap()
}

fn manifest_for(intent: &ReleaseIntentV1, digest: ArtifactDigest, length: u64) -> ArtifactManifestV1 {
    let slot = intent.artifact_slots()[0].clone();
    let attestation = GitHubArtifactAttestationV1 {
        repository: slot.attestation_policy.repository.clone(),
        workflow_path: slot.attestation_policy.workflow_path().to_owned(),
        workflow_commit: slot.attestation_policy.workflow_commit.clone(),
        subject_digest: digest.clone(),
        source_commit: slot.attestation_policy.workflow_commit.clone(),
    };
    ArtifactManifestV1::new(
        intent,
        vec![ArtifactManifestEntryV1 {
            slot,
            digest,
            byte_length: length,
            attestation,
        }],
    )
    .unwrap()
}

fn slot(asset_name: &str) -> ArtifactSlotId {
    let package = ReleasePackageId::new(Ecosystem::Npm, "package").unwrap();
    ArtifactSlotId::new(
        package,
        Version::parse("1.0.0", VersionGrammar::SemVer).unwrap(),
        "linux-x64",
        asset_name,
        GitHubRepository::parse("owner/repository").unwrap(),
        ".github/workflows/release.yml",
        callisto_model::CommitSha::parse("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
    )
    .unwrap()
}

/// `intent_with_slot` plus an npm registry publish of the slot's package.
fn intent_with_slot_and_npm_publish(slot: ArtifactSlotId) -> ReleaseIntentV1 {
    use callisto_model::{
        ExecutionTrustProfileV1, ReleaseDecisionEntry, ReleaseDecisionV1, ReleaseInclusionReason,
        ReleaseInputSnapshotV1, ReleaseOperation, SourceIdentity,
    };
    let source = callisto_model::CommitSha::parse("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap();
    let snapshot = ReleaseInputSnapshotV1::new(SourceIdentity::GitCommit { sha: source }, vec![]).unwrap();
    let decision = ReleaseDecisionV1::new(vec![ReleaseDecisionEntry {
        package: slot.package().clone(),
        target_version: slot.version().clone(),
        reasons: vec![ReleaseInclusionReason::ExplicitSelection],
    }])
    .unwrap();
    let registry = callisto_model::RegistryBindingId::new(
        "npm",
        callisto_model::RegistryBindingDigest::from_normalized_binding("npm"),
    )
    .unwrap();
    let publish =
        ReleaseOperation::registry_publish(slot.package().clone(), slot.version().clone(), registry, vec![]).unwrap();
    let upload = ReleaseOperation::artifact_upload(slot.clone(), vec![]).unwrap();
    ReleaseIntentV1::new(
        decision,
        snapshot,
        ExecutionTrustProfileV1::GitCommit,
        vec![publish, upload],
        vec![slot],
    )
    .unwrap()
}

/// An old workflow's manifest seals the binaries but not the npm tarball: it fails when verified, before the
/// attestation check or any effect, so a half-sealed plan cannot start releasing.
#[test]
fn a_manifest_that_seals_no_tarball_for_an_npm_publish_fails_verification_before_any_check() {
    let directory = tempdir().unwrap();
    let bytes = b"trusted artifact";
    fs::write(directory.path().join("artifact.tar.gz"), bytes).unwrap();
    let intent = intent_with_slot_and_npm_publish(slot("artifact.tar.gz"));
    let manifest = manifest_for(&intent, ArtifactDigest::from_bytes(bytes), bytes.len() as u64);
    let runner = RecordingRunner::default();

    let error = verify_artifact_manifest(&intent, &manifest, directory.path(), &runner).unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::BuildOutputIncomplete {
                tool: "artifact manifest",
                missing: "sealed npm tarball",
                ..
            }
        ),
        "{error:?}"
    );
    assert!(runner.calls.lock().unwrap().is_empty(), "nothing was verified or run");
    assert!(
        require_sealed_publishes(&intent, None).is_err(),
        "no manifest is no seal"
    );
    let no_publishes = intent_with_slot(slot("artifact.tar.gz"));
    assert!(require_sealed_publishes(&no_publishes, None).is_ok());
}

fn npm_set(package: &str, version: &str) -> callisto_model::DistributionSetV1 {
    callisto_model::DistributionSetV1 {
        package: ReleasePackageId::new(Ecosystem::Npm, package).unwrap(),
        version: version.to_owned(),
        files: vec![callisto_model::DistributionFileV1 {
            filename: format!("{package}-{version}.tgz"),
            digest: ArtifactDigest::from_bytes(b"tarball"),
            byte_length: 7,
        }],
    }
}

fn manifest_sealing(intent: &ReleaseIntentV1, sets: Vec<callisto_model::DistributionSetV1>) -> ArtifactManifestV1 {
    ArtifactManifestV1 {
        schema_version: 1,
        intent_digest: intent.digest().clone(),
        source_commit: callisto_model::CommitSha::parse(&"a".repeat(40)).unwrap(),
        entries: Vec::new(),
        distributions: sets,
    }
}

/// Sealing names, sizes and hashes the one tarball npm names for each npm publish of the plan.
#[test]
fn sealing_records_the_tarball_of_every_npm_publish_and_refuses_a_missing_or_irregular_one() {
    let intent = intent_with_slot_and_npm_publish(slot("artifact.tar.gz"));
    let directory = tempdir().unwrap();
    fs::write(directory.path().join("package-1.0.0.tgz"), b"tarball").unwrap();

    let sets = seal_npm_tarballs(&intent, directory.path()).unwrap();
    assert_eq!(sets.len(), 1);
    assert_eq!(
        sets[0].package,
        ReleasePackageId::new(Ecosystem::Npm, "package").unwrap()
    );
    assert_eq!(sets[0].version, "1.0.0");
    assert_eq!(sets[0].files.len(), 1);
    assert_eq!(sets[0].files[0].filename, "package-1.0.0.tgz");
    assert_eq!(sets[0].files[0].digest, ArtifactDigest::from_bytes(b"tarball"));
    assert_eq!(sets[0].files[0].byte_length, 7);

    let empty = tempdir().unwrap();
    assert!(matches!(
        seal_npm_tarballs(&intent, empty.path()),
        Err(GraphError::BuildOutputIncomplete { tool: "npm pack", .. })
    ));
    let directory_named_like_it = tempdir().unwrap();
    fs::create_dir(directory_named_like_it.path().join("package-1.0.0.tgz")).unwrap();
    assert!(matches!(
        seal_npm_tarballs(&intent, directory_named_like_it.path()),
        Err(GraphError::BuildOutputIncomplete { tool: "npm pack", .. })
    ));
}

/// A seal counts only for the package and the version it names.
#[test]
fn a_publish_is_sealed_only_by_a_set_for_its_own_package_and_version() {
    let intent = intent_with_slot_and_npm_publish(slot("artifact.tar.gz"));
    let sealed = |sets| require_sealed_publishes(&intent, Some(&manifest_sealing(&intent, sets)));
    assert!(sealed(vec![npm_set("package", "1.0.0")]).is_ok());
    for wrong in [
        vec![npm_set("package", "2.0.0")],
        vec![npm_set("other", "1.0.0")],
        vec![npm_set("other", "2.0.0")],
        vec![],
    ] {
        assert!(
            matches!(sealed(wrong), Err(GraphError::BuildOutputIncomplete { .. })),
            "a set for another package or version must not seal this publish"
        );
    }
}

#[test]
fn verifies_exact_bytes_and_pinned_github_policy() {
    let directory = tempdir().unwrap();
    let bytes = b"trusted artifact";
    fs::write(directory.path().join("artifact.tar.gz"), bytes).unwrap();
    let intent = intent_with_slot(slot("artifact.tar.gz"));
    let manifest = manifest_for(&intent, ArtifactDigest::from_bytes(bytes), bytes.len() as u64);
    let runner = RecordingRunner::default();

    let verified = verify_artifact_manifest(&intent, &manifest, directory.path(), &runner).unwrap();
    assert_eq!(verified.manifest(), &manifest);
    let calls = runner.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "gh");
    assert!(calls[0].1.windows(2).any(|args| args == ["--repo", "owner/repository"]));
    assert!(calls[0]
        .1
        .windows(2)
        .any(|args| args == ["--signer-workflow", "owner/repository/.github/workflows/release.yml"]));
    assert!(calls[0]
        .1
        .windows(2)
        .any(|args| args == ["--signer-digest", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"]));
    assert!(calls[0]
        .1
        .windows(2)
        .any(|args| args == ["--source-digest", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"]));
    assert!(calls[0].1.contains(&"--deny-self-hosted-runners".to_owned()));
}

/// `--source-digest` pins to the orchestration revision
/// (`attestation.source_commit`), never the release source -- a
/// recovery rerun's manifest binds GitHub's attested source digest to
/// the coordinator workflow's commit, not the older release checkout.
#[test]
fn verify_github_attestation_passes_orchestration_revision_not_release_source() {
    let directory = tempdir().unwrap();
    let bytes = b"trusted artifact";
    fs::write(directory.path().join("artifact.tar.gz"), bytes).unwrap();
    let intent = intent_with_slot(slot("artifact.tar.gz"));
    let release_source = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let orchestration_revision = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    assert_ne!(
        release_source, orchestration_revision,
        "fixture must exercise diverging commits"
    );
    let manifest = manifest_for(&intent, ArtifactDigest::from_bytes(bytes), bytes.len() as u64);
    let runner = RecordingRunner::default();

    verify_artifact_manifest(&intent, &manifest, directory.path(), &runner).unwrap();
    let calls = runner.calls.lock().unwrap();
    assert!(calls[0]
        .1
        .windows(2)
        .any(|args| args == ["--source-digest", orchestration_revision]));
    assert!(!calls[0]
        .1
        .windows(2)
        .any(|args| args == ["--source-digest", release_source]));
}

#[test]
fn rejects_changed_artifact_without_attestation_lookup() {
    let directory = tempdir().unwrap();
    fs::write(directory.path().join("artifact.tar.gz"), b"changed").unwrap();
    let intent = intent_with_slot(slot("artifact.tar.gz"));
    let manifest = manifest_for(&intent, ArtifactDigest::from_bytes(b"original"), 8);
    let runner = RecordingRunner::default();

    assert!(matches!(
        verify_artifact_manifest(&intent, &manifest, directory.path(), &runner),
        Err(GraphError::ArtifactBytesMismatch { .. })
    ));
    assert!(runner.calls.lock().unwrap().is_empty());
}

/// A timed-out `gh attestation verify` must retry through the bounded observation policy, not abort the release.
#[test]
fn a_timed_out_attestation_verify_retries_and_settles() {
    let runner = RecordingRunner::default();
    runner.outputs.lock().unwrap().push_back(Err(CommandError::TimedOut {
        program: "gh".to_owned(),
        seconds: 120,
    }));
    runner.outputs.lock().unwrap().push_back(Ok(CommandOutput {
        exit_code: Some(0),
        stdout: String::new(),
        stderr: String::new(),
    }));
    let sleeper = policy::tests::RecordingSleeper::new();
    let args = ["attestation", "verify"];
    let result = retry_observation(&sleeper, || attempt_attestation_verify(&runner, &args, Path::new(".")));
    assert_eq!(result, Ok(true));
    assert_eq!(sleeper.waits(), vec![std::time::Duration::from_secs(2)]);
    assert_eq!(runner.calls.lock().unwrap().len(), 2);
}

#[cfg(unix)]
#[test]
fn rejects_symlink_artifacts_without_attestation_lookup() {
    use std::os::unix::fs::symlink;
    let directory = tempdir().unwrap();
    let outside = tempdir().unwrap();
    fs::write(outside.path().join("artifact.tar.gz"), b"outside").unwrap();
    symlink(
        outside.path().join("artifact.tar.gz"),
        directory.path().join("artifact.tar.gz"),
    )
    .unwrap();
    let intent = intent_with_slot(slot("artifact.tar.gz"));
    let manifest = manifest_for(&intent, ArtifactDigest::from_bytes(b"outside"), 7);
    let runner = RecordingRunner::default();

    assert!(matches!(
        verify_artifact_manifest(&intent, &manifest, directory.path(), &runner),
        Err(GraphError::UnsafeArtifactPath { .. })
    ));
    assert!(runner.calls.lock().unwrap().is_empty());
}

/// A fake `gh` whose draft release holds no asset and that records every upload.
#[derive(Default)]
struct UploadRecordingGh {
    uploads: std::sync::Mutex<usize>,
}

impl CommandRunner for UploadRecordingGh {
    fn run(&self, _program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        let stdout = if args.first() == Some(&"attestation") {
            String::new()
        } else if args.starts_with(&["release", "upload"]) {
            *self.uploads.lock().unwrap() += 1;
            String::new()
        } else if args.contains(&"graphql") {
            "HTTP/2 200 OK\n\n{\"data\":{\"repository\":{\"release\":{\"databaseId\":1}}}}".to_owned()
        } else {
            let release = serde_json::json!({
                "id": 1, "tag_name": "package@1.0.0", "prerelease": false, "draft": true, "assets": [],
            });
            format!("HTTP/2 200 OK\n\n{release}")
        };
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
        })
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        self.run(program, args, cwd)
    }
}

#[test]
fn an_artifact_changed_after_verification_never_reaches_upload() {
    use crate::commands::release::provider::{
        provider_for, ArtifactUploadOperation, EffectAuthorization, PreparedOperation, ProviderContext,
        ProviderRequest, ReleasePreflight,
    };
    let dir = tempdir().unwrap();
    let original = b"verified-original";
    fs::write(dir.path().join("app.tar.gz"), original).unwrap();
    let slot = slot("app.tar.gz");
    let intent = intent_with_slot(slot.clone());
    let manifest = manifest_for(&intent, ArtifactDigest::from_bytes(original), original.len() as u64);
    let runner = UploadRecordingGh::default();
    let verified = verify_artifact_manifest(&intent, &manifest, dir.path(), &runner).unwrap();
    fs::write(dir.path().join("app.tar.gz"), b"changed-after-verification").unwrap();

    let operation = PreparedOperation::ArtifactUpload(ArtifactUploadOperation {
        slot,
        tag: callisto_model::TagName::parse("package@1.0.0").unwrap(),
        prerelease: false,
    });
    let context = ProviderContext::new(dir.path(), &runner, None);
    let request = ProviderRequest {
        id: intent.operations()[0].id(),
        operation: &operation,
        artifacts: Some(&verified),
    };
    let provider = provider_for(&operation);
    let ReleasePreflight::Proceed { proof } = provider.preflight(&context, &request).unwrap() else {
        panic!("the fixture release holds no asset yet");
    };
    let permit = callisto_model::ApplyPermit::granted_unless_dry_run(false).unwrap();
    let result = provider.publish(
        &context,
        &request,
        &EffectAuthorization {
            permit: &permit,
            proof: &proof,
        },
    );

    assert!(
        matches!(result, Err(GraphError::ArtifactBytesMismatch { .. })),
        "{result:?}"
    );
    assert_eq!(*runner.uploads.lock().unwrap(), 0);
}

#[test]
fn an_unreadable_artifact_is_reported_as_a_read_failure_not_changed_bytes() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("gone.tar.gz");

    let result = check_artifact_bytes(&missing, ArtifactDigest::from_bytes(b"x").as_str(), 1);

    assert!(matches!(result, Err(GraphError::ArtifactRead { .. })), "{result:?}");
}
