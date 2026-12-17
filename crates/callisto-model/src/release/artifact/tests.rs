use crate::{CommitSha, Ecosystem};
use std::cmp::Ordering;
use std::collections::BTreeSet;

use super::super::test_support::{native_intent_with_slot, native_versions, test_intent, test_intent_with_slots};
use super::*;
use crate::release::*;

#[test]
fn durable_native_artifact_manifests_preserve_slots_and_exact_digest_bytes() {
    for (ecosystem, raw) in native_versions() {
        let intent = native_intent_with_slot(ecosystem, raw);
        let slot = intent.artifact_slots()[0].clone();
        let digest = ArtifactDigest::from_bytes(b"binary");
        let manifest = ArtifactManifestV1::new(
            &intent,
            vec![ArtifactManifestEntryV1 {
                attestation: GitHubArtifactAttestationV1 {
                    repository: slot.attestation_policy.repository.clone(),
                    workflow_path: slot.attestation_policy.workflow_path().to_owned(),
                    workflow_commit: slot.attestation_policy.workflow_commit.clone(),
                    subject_digest: digest.clone(),
                    source_commit: slot.attestation_policy.workflow_commit.clone(),
                },
                slot,
                digest,
                byte_length: 6,
            }],
        )
        .unwrap();
        let serialized = serde_json::to_vec(&manifest).unwrap();
        let decoded: ArtifactManifestV1 = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(decoded, manifest);
        decoded.validate_for_intent(&intent).unwrap();
        assert_eq!(decoded.digest(), manifest.digest());
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), serialized);
    }
}

#[test]
fn contextual_release_decoders_reject_cross_grammar_and_non_string_versions() {
    for (ecosystem, raw) in [
        (Ecosystem::Cargo, "1!2.3rc1"),
        (Ecosystem::Npm, "1.2.3a1"),
        (Ecosystem::Pypi, "1.2.3-alpha.beta"),
    ] {
        let intent = native_intent_with_slot(ecosystem, "1.2.3");
        let mut entry = serde_json::to_value(&intent.decision().entries()[0]).unwrap();
        let mut operation = serde_json::to_value(&intent.operations()[0].id).unwrap();
        let mut slot = serde_json::to_value(&intent.artifact_slots()[0]).unwrap();
        for invalid in [serde_json::json!(raw), serde_json::json!(123), serde_json::Value::Null] {
            entry["targetVersion"] = invalid.clone();
            operation["version"] = invalid.clone();
            slot["version"] = invalid;
            assert!(serde_json::from_value::<ReleaseDecisionEntry>(entry.clone()).is_err());
            assert!(serde_json::from_value::<ReleaseOperationId>(operation.clone()).is_err());
            assert!(serde_json::from_value::<ArtifactSlotId>(slot.clone()).is_err());
        }
    }
}

#[test]
fn contextual_release_wire_keeps_unknown_and_duplicate_field_rejection() {
    let intent = native_intent_with_slot(Ecosystem::Pypi, "1.2.3");
    let mut entry = serde_json::to_value(&intent.decision().entries()[0]).unwrap();
    entry["extra"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ReleaseDecisionEntry>(entry).is_err());
    let mut operation = serde_json::to_value(&intent.operations()[0].id).unwrap();
    operation["extra"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ReleaseOperationId>(operation).is_err());
    let mut slot = serde_json::to_value(&intent.artifact_slots()[0]).unwrap();
    slot["extra"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ArtifactSlotId>(slot).is_err());
    assert!(serde_json::from_str::<ReleaseDecisionEntry>(
            r#"{"package":"pypi/example","targetVersion":"1.2.3","targetVersion":"1.2.3","reasons":[{"kind":"explicitSelection"}]}"#
        )
        .is_err());
    let operation = serde_json::to_string(&intent.operations()[0].id).unwrap();
    let duplicate = operation.replacen('{', "{\"version\":\"1.2.3\",", 1);
    assert!(serde_json::from_str::<ReleaseOperationId>(&duplicate).is_err());
    let slot = serde_json::to_string(&intent.artifact_slots()[0]).unwrap();
    let duplicate = slot.replacen('{', "{\"version\":\"1.2.3\",", 1);
    assert!(serde_json::from_str::<ArtifactSlotId>(&duplicate).is_err());
}

#[test]
fn artifact_manifest_requires_exact_slot_digest_and_source_binding() {
    let package = ReleasePackageId::parse("cargo/demo").unwrap();
    let version = Version::semver(1, 0, 0);
    let slot = ArtifactSlotId::new(
        package.clone(),
        version.clone(),
        "x86_64-unknown-linux-gnu",
        "demo.tar.gz",
        GitHubRepository::parse("orin-dx/callisto").unwrap(),
        ".github/workflows/release.yml",
        CommitSha::parse(&"b".repeat(40)).unwrap(),
    )
    .unwrap();
    let operation = ReleaseOperation::artifact_upload(slot.clone(), vec![]).unwrap();
    let intent = test_intent_with_slots(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]),
        vec![operation],
        vec![slot.clone()],
    )
    .unwrap();
    let digest = ArtifactDigest::from_bytes(b"binary");
    let manifest = ArtifactManifestV1::new(
        &intent,
        vec![ArtifactManifestEntryV1 {
            slot,
            digest: digest.clone(),
            byte_length: 6,
            attestation: GitHubArtifactAttestationV1 {
                repository: GitHubRepository::parse("orin-dx/callisto").unwrap(),
                workflow_path: ".github/workflows/release.yml".to_string(),
                workflow_commit: CommitSha::parse(&"b".repeat(40)).unwrap(),
                subject_digest: digest,
                source_commit: CommitSha::parse(&"b".repeat(40)).unwrap(),
            },
        }],
    )
    .unwrap();
    manifest.validate_for_intent(&intent).unwrap();
}

/// Top-level `source_commit` pins to the release source (the
/// intent's immutable snapshot), never the orchestration revision that
/// attested the binary -- a recovery rerun deliberately builds an older
/// release commit with current coordinator workflow code, so these two
/// facts differ and must not be conflated.
#[test]
fn artifact_manifest_source_commit_is_release_source_not_orchestration_revision() {
    let package = ReleasePackageId::parse("cargo/demo").unwrap();
    let version = Version::semver(1, 0, 0);
    let release_source = CommitSha::parse(&"a".repeat(40)).unwrap();
    let orchestration_revision = CommitSha::parse(&"c".repeat(40)).unwrap();
    assert_ne!(
        release_source, orchestration_revision,
        "fixture must exercise diverging commits"
    );
    let slot = ArtifactSlotId::new(
        package,
        version,
        "x86_64-unknown-linux-gnu",
        "demo.tar.gz",
        GitHubRepository::parse("orin-dx/callisto").unwrap(),
        ".github/workflows/release.yml",
        orchestration_revision.clone(),
    )
    .unwrap();
    let operation = ReleaseOperation::artifact_upload(slot.clone(), vec![]).unwrap();
    let intent = test_intent_with_slots(
        ReleaseInputSnapshotV1::new(
            SourceIdentity::GitCommit {
                sha: release_source.clone(),
            },
            vec![],
        ),
        vec![operation],
        vec![slot.clone()],
    )
    .unwrap();
    let digest = ArtifactDigest::from_bytes(b"binary");
    let manifest = ArtifactManifestV1::new(
        &intent,
        vec![ArtifactManifestEntryV1 {
            slot,
            digest: digest.clone(),
            byte_length: 6,
            attestation: GitHubArtifactAttestationV1 {
                repository: GitHubRepository::parse("orin-dx/callisto").unwrap(),
                workflow_path: ".github/workflows/release.yml".to_string(),
                workflow_commit: orchestration_revision.clone(),
                subject_digest: digest,
                source_commit: orchestration_revision.clone(),
            },
        }],
    )
    .unwrap();
    assert_eq!(manifest.source_commit, release_source);
    assert_ne!(manifest.source_commit, orchestration_revision);
}

/// An entry whose `attestation.source_commit` is set to the
/// release source instead of the orchestration revision (when the two
/// differ) is rejected -- otherwise a recovery rerun's manifest would
/// silently bind GitHub's attested source digest to the wrong commit.
#[test]
fn artifact_manifest_rejects_attestation_source_commit_swapped_for_release_source() {
    let package = ReleasePackageId::parse("cargo/demo").unwrap();
    let version = Version::semver(1, 0, 0);
    let release_source = CommitSha::parse(&"a".repeat(40)).unwrap();
    let orchestration_revision = CommitSha::parse(&"c".repeat(40)).unwrap();
    assert_ne!(
        release_source, orchestration_revision,
        "fixture must exercise diverging commits"
    );
    let slot = ArtifactSlotId::new(
        package,
        version,
        "x86_64-unknown-linux-gnu",
        "demo.tar.gz",
        GitHubRepository::parse("orin-dx/callisto").unwrap(),
        ".github/workflows/release.yml",
        orchestration_revision.clone(),
    )
    .unwrap();
    let operation = ReleaseOperation::artifact_upload(slot.clone(), vec![]).unwrap();
    let intent = test_intent_with_slots(
        ReleaseInputSnapshotV1::new(
            SourceIdentity::GitCommit {
                sha: release_source.clone(),
            },
            vec![],
        ),
        vec![operation],
        vec![slot.clone()],
    )
    .unwrap();
    let digest = ArtifactDigest::from_bytes(b"binary");
    let result = ArtifactManifestV1::new(
        &intent,
        vec![ArtifactManifestEntryV1 {
            slot,
            digest: digest.clone(),
            byte_length: 6,
            attestation: GitHubArtifactAttestationV1 {
                repository: GitHubRepository::parse("orin-dx/callisto").unwrap(),
                workflow_path: ".github/workflows/release.yml".to_string(),
                workflow_commit: orchestration_revision,
                subject_digest: digest,
                // Swapped: release source instead of the orchestration revision.
                source_commit: release_source,
            },
        }],
    );
    assert!(matches!(result, Err(ArtifactManifestError::MismatchedAttestation)));
}

/// Two `ArtifactUpload` operations that share package/version/platform/asset_name
/// but differ only in `attestation_policy` are distinct `ArtifactSlotId`s and must
/// remain distinct `ReleaseOperationId`s under `Ord`, not just `Eq` -- otherwise
/// `BTreeSet`/`BTreeMap` keys silently collapse them (the `a.cmp(b) == Equal implies
/// a == b` invariant those collections require).
#[test]
fn artifact_upload_ids_differing_only_by_attestation_policy_stay_distinct_under_ord() {
    let package = ReleasePackageId::parse("cargo/demo").unwrap();
    let version = Version::semver(1, 0, 0);
    let slot_a = ArtifactSlotId::new(
        package.clone(),
        version.clone(),
        "x86_64-unknown-linux-gnu",
        "demo.tar.gz",
        GitHubRepository::parse("orin-dx/callisto").unwrap(),
        ".github/workflows/release.yml",
        CommitSha::parse(&"a".repeat(40)).unwrap(),
    )
    .unwrap();
    let slot_b = ArtifactSlotId::new(
        package,
        version,
        "x86_64-unknown-linux-gnu",
        "demo.tar.gz",
        GitHubRepository::parse("orin-dx/callisto").unwrap(),
        ".github/workflows/release.yml",
        CommitSha::parse(&"b".repeat(40)).unwrap(),
    )
    .unwrap();
    assert_ne!(slot_a, slot_b, "the two slots must differ only by attestation_policy");

    let id_a = ReleaseOperationId::artifact_upload(slot_a.clone());
    let id_b = ReleaseOperationId::artifact_upload(slot_b.clone());

    assert_ne!(id_a, id_b, "distinct attestation policies must stay Eq-distinct");
    assert_ne!(
        id_a.cmp(&id_b),
        Ordering::Equal,
        "distinct attestation policies must not compare Ord::Equal"
    );

    let mut ids = BTreeSet::new();
    assert!(ids.insert(id_a.clone()), "first id must insert");
    assert!(
        ids.insert(id_b.clone()),
        "second id must NOT be displaced by the first in a BTreeSet"
    );
    assert_eq!(ids.len(), 2);

    // Exercise the real ReleaseIntentV1::new / validate_operations path: this must
    // NOT be rejected as a duplicate operation.
    let op_a = ReleaseOperation::artifact_upload(slot_a.clone(), vec![]).unwrap();
    let op_b = ReleaseOperation::artifact_upload(slot_b.clone(), vec![]).unwrap();
    let (first, second) = if op_a.id() <= op_b.id() {
        (op_a, op_b)
    } else {
        (op_b, op_a)
    };
    let (first_slot, second_slot) = if first.id() == &id_a {
        (slot_a, slot_b)
    } else {
        (slot_b, slot_a)
    };
    let intent = test_intent_with_slots(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("d".repeat(40)).unwrap(), vec![]),
        vec![first, second],
        vec![first_slot, second_slot],
    );
    assert!(
        intent.is_ok(),
        "two artifact uploads differing only by attestation_policy must not collide: {intent:?}"
    );
}

/// Sibling instance of the same `.render()`-only defect, found in
/// `ArtifactSlotId::cmp` (a different type in the same file) while
/// auditing `ReleaseOperationId` above. Same construction: two slots
/// identical in every field except `version.grammar()`.
#[test]
fn artifact_slot_ids_differing_only_by_version_grammar_stay_distinct_under_ord() {
    let package = ReleasePackageId::parse("cargo/demo").unwrap();
    let v_semver = Version::parse("1.2.3", VersionGrammar::SemVer).unwrap();
    let v_pep440 = Version::parse("1.2.3", VersionGrammar::Pep440).unwrap();
    assert_eq!(v_semver.render(), v_pep440.render());

    let slot_a = ArtifactSlotId::new(
        package,
        v_semver,
        "x86_64-unknown-linux-gnu",
        "demo.tar.gz",
        GitHubRepository::parse("orin-dx/callisto").unwrap(),
        ".github/workflows/release.yml",
        CommitSha::parse(&"a".repeat(40)).unwrap(),
    )
    .unwrap();
    // `new` refuses a PEP 440 version for a Cargo package, so the second slot is edited in place.
    let mut slot_b = slot_a.clone();
    slot_b.version = v_pep440;

    assert_ne!(slot_a, slot_b, "distinct version grammars must stay Eq-distinct");
    assert_ne!(
        slot_a.cmp(&slot_b),
        Ordering::Equal,
        "distinct version grammars must not compare Ord::Equal"
    );

    let mut slots = BTreeSet::new();
    assert!(slots.insert(slot_a), "first slot must insert");
    assert!(
        slots.insert(slot_b),
        "second slot must NOT be displaced by the first in a BTreeSet"
    );
    assert_eq!(slots.len(), 2);
}

fn python_intent(names: &[&str]) -> ReleaseIntentV1 {
    let operations = names
        .iter()
        .map(|name| {
            ReleaseOperation::registry_publish(
                ReleasePackageId::new(Ecosystem::Pypi, name).unwrap(),
                Version::parse_for_ecosystem("1.0.0", Ecosystem::Pypi).unwrap(),
                super::super::test_support::registry_binding("pypi"),
                vec![],
            )
            .unwrap()
        })
        .collect();
    test_intent_with_slots(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]),
        operations,
        vec![],
    )
    .unwrap()
}

fn file(filename: &str) -> DistributionFileV1 {
    DistributionFileV1 {
        filename: filename.to_string(),
        digest: ArtifactDigest::from_bytes(filename.as_bytes()),
        byte_length: filename.len() as u64,
    }
}

fn set(name: &str, files: &[&str]) -> DistributionSetV1 {
    DistributionSetV1 {
        package: ReleasePackageId::new(Ecosystem::Pypi, name).unwrap(),
        version: "1.0.0".to_string(),
        files: files.iter().map(|name| file(name)).collect(),
    }
}

fn full_set(name: &str) -> DistributionSetV1 {
    set(
        name,
        &[
            &format!("{name}-1.0.0-py3-none-any.whl"),
            &format!("{name}-1.0.0.tar.gz"),
        ],
    )
}

#[test]
fn a_manifest_without_python_sets_serializes_without_the_field() {
    let intent = native_intent_with_slot(Ecosystem::Cargo, "1.2.3");
    let manifest = ArtifactManifestV1::new(&intent, vec![]);
    // The slot roster is not empty, so an empty entry list is the mismatch that proves `new` still checks it.
    assert!(matches!(manifest, Err(ArtifactManifestError::MismatchedSlotRoster)));
    let intent = python_intent(&["demo"]);
    let manifest = ArtifactManifestV1::new(&intent, vec![]).unwrap();
    assert!(!serde_json::to_string(&manifest).unwrap().contains("distributions"));
    manifest.validate_for_intent(&intent).unwrap();
}

#[test]
fn sealed_python_sets_round_trip_sorted_and_bind_to_the_intent() {
    let intent = python_intent(&["alpha", "beta"]);
    let manifest =
        ArtifactManifestV1::with_distributions(&intent, vec![], vec![full_set("beta"), full_set("alpha")]).unwrap();
    assert_eq!(manifest.distributions[0].package.to_string(), "pypi/alpha");
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let decoded: ArtifactManifestV1 = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(decoded, manifest);
    decoded.validate_for_intent(&intent).unwrap();
    assert_ne!(
        manifest.digest(),
        ArtifactManifestV1::new(&intent, vec![]).unwrap().digest()
    );
}

#[test]
fn sealed_python_sets_must_cover_exactly_the_intent_python_publishes() {
    let intent = python_intent(&["alpha", "beta"]);
    let partial = ArtifactManifestV1::with_distributions(&intent, vec![], vec![full_set("alpha")]);
    assert!(matches!(
        partial,
        Err(ArtifactManifestError::MismatchedDistributionRoster)
    ));
    let stray = ArtifactManifestV1::with_distributions(
        &intent,
        vec![],
        vec![full_set("alpha"), full_set("beta"), full_set("gamma")],
    );
    assert!(matches!(
        stray,
        Err(ArtifactManifestError::MismatchedDistributionRoster)
    ));
    let mut other_version = full_set("beta");
    other_version.version = "2.0.0".to_string();
    let wrong = ArtifactManifestV1::with_distributions(&intent, vec![], vec![full_set("alpha"), other_version]);
    assert!(matches!(
        wrong,
        Err(ArtifactManifestError::MismatchedDistributionRoster)
    ));
}

#[test]
fn a_sealed_python_set_is_rejected_when_malformed() {
    let intent = python_intent(&["demo"]);
    let build = |set: DistributionSetV1| ArtifactManifestV1::with_distributions(&intent, vec![], vec![set]);
    assert!(matches!(
        build(set("demo", &["demo-1.0.0.tar.gz"])),
        Err(ArtifactManifestError::IncompleteDistributionSet)
    ));
    assert!(matches!(
        build(set("demo", &["demo-1.0.0-py3-none-any.whl"])),
        Err(ArtifactManifestError::IncompleteDistributionSet)
    ));
    assert!(matches!(
        build(set("demo", &["../demo-1.0.0-py3-none-any.whl", "demo-1.0.0.tar.gz"])),
        Err(ArtifactManifestError::UnsafeDistributionFile)
    ));
    assert!(matches!(
        build(set(
            "demo",
            &["demo-1.0.0-py3-none-any.whl", "demo-1.0.0.tar.gz", "demo-1.0.0.tar.gz"]
        )),
        Err(ArtifactManifestError::DuplicateDistributionFile)
    ));
    assert!(matches!(
        build(set("demo", &["other-1.0.0-py3-none-any.whl", "demo-1.0.0.tar.gz"])),
        Err(ArtifactManifestError::ForeignDistributionFile)
    ));
    assert!(matches!(
        build(set("demo", &["demo-1.0.1-py3-none-any.whl", "demo-1.0.0.tar.gz"])),
        Err(ArtifactManifestError::ForeignDistributionFile)
    ));
    let intent = python_intent(&["demo"]);
    let twice = ArtifactManifestV1::with_distributions(&intent, vec![], vec![full_set("demo"), full_set("demo")]);
    assert!(matches!(twice, Err(ArtifactManifestError::DuplicateDistributionSet)));
}

/// An npm owner with a registry publish and one platform package, which is published under its own name.
fn npm_intent() -> ReleaseIntentV1 {
    let owner = ReleasePackageId::new(Ecosystem::Npm, "@s/cli").unwrap();
    let version = Version::parse_for_ecosystem("1.0.0", Ecosystem::Npm).unwrap();
    let platform = PlatformPackageV1::new(
        ReleasePackageId::new(Ecosystem::Npm, "@s/cli-linux-x64-gnu").unwrap(),
        "npm/linux-x64-gnu",
    )
    .unwrap();
    let registry = super::super::test_support::registry_binding("npm");
    let operations = vec![
        ReleaseOperation::registry_publish(owner.clone(), version.clone(), registry.clone(), vec![]).unwrap(),
        ReleaseOperation::new(
            ReleaseOperationId::platform_publish(owner, version, registry, platform),
            vec![],
        )
        .unwrap(),
    ];
    test_intent_with_slots(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]),
        operations,
        vec![],
    )
    .unwrap()
}

/// An intent publishing a crate and an npm package, which only the crate's publish belongs to Cargo.
#[test]
fn cargo_publishes_name_only_the_crates_of_the_plan() {
    let crate_id = ReleasePackageId::new(Ecosystem::Cargo, "core").unwrap();
    let npm_id = ReleasePackageId::new(Ecosystem::Npm, "web").unwrap();
    let operations = vec![
        ReleaseOperation::registry_publish(
            crate_id,
            Version::parse_for_ecosystem("1.0.0", Ecosystem::Cargo).unwrap(),
            super::super::test_support::registry_binding("crates"),
            vec![],
        )
        .unwrap(),
        ReleaseOperation::registry_publish(
            npm_id,
            Version::parse_for_ecosystem("1.0.0", Ecosystem::Npm).unwrap(),
            super::super::test_support::registry_binding("npm"),
            vec![],
        )
        .unwrap(),
    ];
    let intent = test_intent_with_slots(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]),
        operations,
        vec![],
    )
    .unwrap();
    let names: Vec<String> = cargo_publishes(&intent)
        .into_iter()
        .map(|(package, version)| format!("{package} {version}"))
        .collect();
    assert_eq!(names, ["cargo/core 1.0.0"]);
    assert!(cargo_publishes(&python_intent(&["demo"])).is_empty());
}

fn npm_set(name: &str, files: &[&str]) -> DistributionSetV1 {
    DistributionSetV1 {
        package: ReleasePackageId::new(Ecosystem::Npm, name).unwrap(),
        version: "1.0.0".to_string(),
        files: files.iter().map(|name| file(name)).collect(),
    }
}

fn tgz(name: &str) -> String {
    npm_tarball_filename(name, &Version::parse_for_ecosystem("1.0.0", Ecosystem::Npm).unwrap())
}

fn npm_sets() -> Vec<DistributionSetV1> {
    vec![
        npm_set("@s/cli", &[&tgz("@s/cli")]),
        npm_set("@s/cli-linux-x64-gnu", &[&tgz("@s/cli-linux-x64-gnu")]),
    ]
}

#[test]
fn npm_publishes_name_each_published_package_and_a_platform_by_its_own_name() {
    let intent = npm_intent();
    let names: Vec<String> = npm_publishes(&intent)
        .into_iter()
        .map(|(package, version)| format!("{package} {version}"))
        .collect();
    assert_eq!(names, ["npm/@s/cli 1.0.0", "npm/@s/cli-linux-x64-gnu 1.0.0"]);
    assert!(python_publishes(&intent).is_empty());
    assert!(has_sealable_publishes(&intent));
}

#[test]
fn sealed_npm_sets_cover_every_npm_publish_and_round_trip() {
    let intent = npm_intent();
    let manifest = ArtifactManifestV1::with_distributions(&intent, vec![], npm_sets()).unwrap();
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let decoded: ArtifactManifestV1 = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(decoded, manifest);
    decoded.validate_for_intent(&intent).unwrap();
    let orchestration = CommitSha::parse(&"b".repeat(40)).unwrap();
    ReleaseRunEnvelopeV1::new(orchestration, &intent, Some(manifest.digest())).unwrap();

    let partial = ArtifactManifestV1::with_distributions(&intent, vec![], vec![npm_sets().remove(0)]);
    assert!(matches!(
        partial,
        Err(ArtifactManifestError::MismatchedDistributionRoster)
    ));
}

#[test]
fn a_sealed_npm_set_is_exactly_the_one_tarball_npm_names() {
    let intent = npm_intent();
    let seal = |first: DistributionSetV1| {
        ArtifactManifestV1::with_distributions(&intent, vec![], vec![first, npm_sets().remove(1)])
    };
    assert!(matches!(
        seal(npm_set("@s/cli", &[])),
        Err(ArtifactManifestError::IncompleteDistributionSet)
    ));
    assert!(matches!(
        seal(npm_set("@s/cli", &[&tgz("@s/cli"), "extra-1.0.0.tgz"])),
        Err(ArtifactManifestError::IncompleteDistributionSet)
    ));
    for wrong in [
        tgz("@s/cli").replace("-1.0.0", "-1.0.1"),
        "other-1.0.0.tgz".to_owned(),
        "s-cli-1.0.0.tar.gz".to_owned(),
        "s-cli-1.0.0.tgz".to_owned(),
    ] {
        assert!(
            matches!(
                seal(npm_set("@s/cli", &[&wrong])),
                Err(ArtifactManifestError::ForeignDistributionFile)
            ),
            "{wrong}"
        );
    }
    assert!(matches!(
        seal(npm_set("@s/cli", &["../s-cli-1.0.0.tgz"])),
        Err(ArtifactManifestError::UnsafeDistributionFile)
    ));
}

#[test]
fn an_npm_set_in_a_python_only_intent_is_a_mismatched_roster() {
    let intent = python_intent(&["demo"]);
    let sealed = ArtifactManifestV1::with_distributions(
        &intent,
        vec![],
        vec![full_set("demo"), npm_set("@s/cli", &[&tgz("@s/cli")])],
    );
    assert!(matches!(
        sealed,
        Err(ArtifactManifestError::MismatchedDistributionRoster)
    ));
}

#[test]
fn a_python_only_intent_accepts_a_manifest_digest_in_its_envelope() {
    let intent = python_intent(&["demo"]);
    let manifest = ArtifactManifestV1::with_distributions(&intent, vec![], vec![full_set("demo")]).unwrap();
    let orchestration = CommitSha::parse(&"b".repeat(40)).unwrap();
    ReleaseRunEnvelopeV1::new(orchestration.clone(), &intent, Some(manifest.digest())).unwrap();
    ReleaseRunEnvelopeV1::new(orchestration.clone(), &intent, None).unwrap();
    let cargo = test_intent(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]),
        vec![ReleaseOperation::registry_publish(
            ReleasePackageId::new(Ecosystem::Cargo, "demo").unwrap(),
            Version::semver(1, 0, 0),
            super::super::test_support::registry_binding("crates"),
            vec![],
        )
        .unwrap()],
    )
    .unwrap();
    assert!(matches!(
        ReleaseRunEnvelopeV1::new(orchestration, &cargo, Some(manifest.digest())),
        Err(ReleaseRunEnvelopeError::UnexpectedArtifactManifest)
    ));
}

/// `.` names the directory an asset path is joined onto, not a file in it.
#[test]
fn artifact_slot_components_reject_dot_and_dot_dot() {
    let slot = |platform: &str, asset: &str| {
        ArtifactSlotId::new(
            ReleasePackageId::new(Ecosystem::Cargo, "demo").unwrap(),
            Version::semver(1, 0, 0),
            platform,
            asset,
            GitHubRepository::parse("orin-dx/callisto").unwrap(),
            ".github/workflows/release.yml",
            CommitSha::parse(&"b".repeat(40)).unwrap(),
        )
    };
    for (platform, asset) in [(".", "a.tar.gz"), ("linux", "."), ("..", "a.tar.gz"), ("linux", "..")] {
        assert!(
            matches!(slot(platform, asset), Err(ArtifactSlotError::UnsafeSlotComponent)),
            "unsafe slot component accepted: {platform:?}/{asset:?}"
        );
    }
    assert!(slot("x86_64-unknown-linux-gnu", "callisto.tar.gz").is_ok());
}

#[test]
fn an_artifact_slot_rejects_a_version_its_package_would_not_decode() {
    assert!(matches!(
        ArtifactSlotId::new(
            ReleasePackageId::new(Ecosystem::Pypi, "demo").unwrap(),
            Version::semver(1, 2, 3),
            "linux-x64",
            "demo.tar.gz",
            GitHubRepository::parse("owner/repo").unwrap(),
            RELEASE_COORDINATOR_WORKFLOW_PATH,
            CommitSha::parse(&"b".repeat(40)).unwrap(),
        ),
        Err(ArtifactSlotError::ForeignVersion { .. })
    ));
}
