use std::collections::BTreeMap;

use crate::Ecosystem;

use super::super::test_support::{native_intent_with_slot, native_versions, registry_binding, test_intent};
use super::*;
use crate::release::*;

#[test]
fn durable_native_intents_preserve_operation_prerequisites_slots_and_digest() {
    for (ecosystem, raw) in native_versions() {
        let intent = native_intent_with_slot(ecosystem, raw);
        let serialized = serde_json::to_vec(&intent).unwrap();
        let decoded: ReleaseIntentV1 = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(decoded, intent);
        assert_eq!(decoded.digest(), intent.digest());
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), serialized);
        for operation in &decoded.operations {
            assert_eq!(operation.id.version.grammar(), ecosystem.version_grammar());
            assert_eq!(operation.id.version.render(), raw);
            for prerequisite in &operation.prerequisites {
                assert_eq!(prerequisite.version.grammar(), ecosystem.version_grammar());
            }
        }
        assert_eq!(decoded.artifact_slots[0].version().render(), raw);
        assert_eq!(
            decoded.artifact_slots[0].version().grammar(),
            ecosystem.version_grammar()
        );
    }
}

#[test]
fn durable_prerequisites_decode_with_their_own_package_ecosystem() {
    let cargo = ReleaseOperation::tag(
        ReleasePackageId::parse("cargo/upstream").unwrap(),
        Version::semver(1, 2, 3),
        vec![],
    )
    .unwrap();
    let python = ReleaseOperation::tag(
        ReleasePackageId::parse("pypi/downstream").unwrap(),
        Version::parse_for_ecosystem("1.2.3", Ecosystem::Pypi).unwrap(),
        vec![cargo.id.clone()],
    )
    .unwrap();
    let intent = test_intent(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]),
        vec![cargo, python],
    )
    .unwrap();
    let decoded: ReleaseIntentV1 = serde_json::from_slice(&serde_json::to_vec(&intent).unwrap()).unwrap();
    assert_eq!(decoded, intent);
    assert_eq!(decoded.operations[1].id.version.grammar(), VersionGrammar::Pep440);
    assert_eq!(
        decoded.operations[1].prerequisites[0].version.grammar(),
        VersionGrammar::SemVer
    );
}

#[test]
fn native_decision_and_intent_validation_stays_strict() {
    let intent = native_intent_with_slot(Ecosystem::Pypi, "1.2.3");
    let decision = serde_json::to_value(&intent.decision).unwrap();
    let mut tampered = decision.clone();
    tampered["entries"][0]["targetVersion"] = serde_json::json!("1.2.4");
    let error = serde_json::from_value::<ReleaseDecisionV1>(tampered).unwrap_err();
    assert!(error.to_string().contains("digest does not match"));
    let mut unsupported = decision.clone();
    unsupported["schemaVersion"] = serde_json::json!(9);
    assert!(serde_json::from_value::<ReleaseDecisionV1>(unsupported)
        .unwrap_err()
        .to_string()
        .contains("unsupported release decision schema version 9"));
    let mut missing_reason = decision.clone();
    missing_reason["entries"][0]["reasons"] = serde_json::json!([]);
    assert!(serde_json::from_value::<ReleaseDecisionV1>(missing_reason).is_err());
    let mut duplicate = decision;
    let entry = duplicate["entries"][0].clone();
    duplicate["entries"].as_array_mut().unwrap().push(entry);
    assert!(serde_json::from_value::<ReleaseDecisionV1>(duplicate).is_err());

    let wire = serde_json::to_value(&intent).unwrap();
    let mut changed = wire.clone();
    changed["snapshot"]["source"]["sha"] = serde_json::json!("c".repeat(40));
    assert!(serde_json::from_value::<ReleaseIntentV1>(changed)
        .unwrap_err()
        .to_string()
        .contains("digest"));
    let mut changed = wire.clone();
    changed["operations"][0]["id"]["version"] = serde_json::json!("1.2.4");
    assert!(serde_json::from_value::<ReleaseIntentV1>(changed).is_err());
    let mut changed = wire.clone();
    changed["operations"][3]["id"]["role"]["slot"]["version"] = serde_json::json!("1.2.4");
    assert!(serde_json::from_value::<ReleaseIntentV1>(changed).is_err());
    let mut changed = wire;
    changed["schemaVersion"] = serde_json::json!(9);
    assert!(serde_json::from_value::<ReleaseIntentV1>(changed).is_err());
}

#[test]
fn registry_binding_is_credential_free_and_part_of_operation_identity() {
    let first = RegistryBindingId::new(
        "crates-io",
        RegistryBindingDigest::from_normalized_binding("https://index.example.test/v1"),
    )
    .unwrap();
    let second = RegistryBindingId::new(
        "crates-io",
        RegistryBindingDigest::from_normalized_binding("https://mirror.example.test/v1"),
    )
    .unwrap();
    assert_ne!(first, second);

    let wire = serde_json::to_string(&first).unwrap();
    assert!(wire.contains("registryKey"));
    assert!(wire.contains("bindingDigest"));
    assert!(!wire.contains("example.test"));
    assert!(!wire.contains("token"));

    let package = ReleasePackageId::parse("cargo/callisto-model").unwrap();
    let version = Version::semver(1, 2, 3);
    let first_operation = ReleaseOperationId::registry_publish(package.clone(), version.clone(), first);
    let second_operation = ReleaseOperationId::registry_publish(package, version, second);
    assert_ne!(first_operation, second_operation);
    assert_ne!(
        operation_id_text(&first_operation),
        operation_id_text(&second_operation)
    );
}

#[test]
fn release_intent_rejects_noncanonical_duplicate_and_cyclic_dags() {
    let package = ReleasePackageId::parse("cargo/callisto-model").unwrap();
    let version = Version::semver(1, 2, 3);
    let publish =
        ReleaseOperation::registry_publish(package.clone(), version.clone(), registry_binding("crates-io"), vec![])
            .unwrap();
    let tag = ReleaseOperation::tag(package, version, vec![publish.id().clone()]).unwrap();
    let snapshot = ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]);

    let reversed = test_intent(snapshot.clone(), vec![tag.clone(), publish.clone()]);
    assert!(matches!(reversed, Err(ReleaseIntentError::NonCanonicalOperationOrder)));

    let duplicate = test_intent(snapshot, vec![publish.clone(), publish]);
    assert!(matches!(duplicate, Err(ReleaseIntentError::DuplicateOperation { .. })));

    let mut cycle_publish = ReleaseOperation::registry_publish(
        ReleasePackageId::parse("cargo/callisto-model").unwrap(),
        Version::semver(1, 2, 3),
        registry_binding("crates-io"),
        vec![tag.id().clone()],
    )
    .unwrap();
    // The public constructor permits referring to a distinct operation; intent validation owns cycle detection.
    cycle_publish.prerequisites = vec![tag.id().clone()];
    let cycle = test_intent(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("b".repeat(40)).unwrap(), vec![]),
        vec![cycle_publish, tag],
    );
    assert!(matches!(cycle, Err(ReleaseIntentError::Cycle { .. })));
}

fn tag_id(index: usize) -> ReleaseOperationId {
    ReleaseOperationId::tag(
        ReleasePackageId::parse(&format!("cargo/p{index:03}")).unwrap(),
        Version::semver(1, 0, 0),
    )
}

/// The order the previous hand-written Kahn pass produced, kept as the oracle for the shared implementation.
fn reference_order(prerequisites: &BTreeMap<ReleaseOperationId, Vec<ReleaseOperationId>>) -> Vec<ReleaseOperationId> {
    let mut remaining: BTreeMap<_, usize> = prerequisites.iter().map(|(id, p)| (id.clone(), p.len())).collect();
    let mut dependents = BTreeMap::<ReleaseOperationId, Vec<ReleaseOperationId>>::new();
    for (id, prerequisites) in prerequisites {
        for prerequisite in prerequisites {
            dependents.entry(prerequisite.clone()).or_default().push(id.clone());
        }
    }
    let mut ready: BTreeSet<_> = remaining
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(id, _)| id.clone())
        .collect();
    let mut ordered = Vec::new();
    while let Some(id) = ready.pop_first() {
        ordered.push(id.clone());
        for dependent in dependents.get(&id).into_iter().flatten() {
            let count = remaining.get_mut(dependent).unwrap();
            *count -= 1;
            if *count == 0 {
                ready.insert(dependent.clone());
            }
        }
    }
    ordered
}

proptest::proptest! {
    /// Any acyclic roster orders exactly as the previous implementation did, whatever order it is supplied in.
    #[test]
    fn the_shared_order_matches_the_previous_implementation(
        size in 1usize..14,
        edges in proptest::collection::vec((0usize..14, 0usize..14), 0..40),
        reverse in proptest::bool::ANY,
    ) {
        let mut prerequisites: BTreeMap<ReleaseOperationId, Vec<ReleaseOperationId>> =
            (0..size).map(|i| (tag_id(i), Vec::new())).collect();
        for (a, b) in edges {
            let (low, high) = ((a % size).min(b % size), (a % size).max(b % size));
            if low != high {
                // Edges only point from a higher index to a lower one, so the roster is acyclic.
                prerequisites.get_mut(&tag_id(high)).unwrap().push(tag_id(low));
            }
        }
        for list in prerequisites.values_mut() {
            list.sort();
            list.dedup();
        }
        let mut supplied: Vec<_> = prerequisites.clone().into_iter().collect();
        if reverse {
            supplied.reverse();
        }
        proptest::prop_assert_eq!(
            canonical_operation_order(supplied).unwrap(),
            reference_order(&prerequisites)
        );
    }
}

#[test]
fn a_cycle_names_an_operation_on_it_and_a_long_chain_does_not_overflow_the_stack() {
    let (a, b, c) = (tag_id(1), tag_id(2), tag_id(3));
    let error = canonical_operation_order([
        (a.clone(), vec![c.clone()]),
        (b.clone(), vec![a.clone()]),
        (c.clone(), vec![b.clone()]),
    ])
    .unwrap_err();
    match error {
        ReleaseIntentError::Cycle { id } => assert!([a, b, c].contains(&*id)),
        other => panic!("expected a cycle, got {other:?}"),
    }

    let chain = (0..50_000usize).map(|i| (tag_id(i), if i == 0 { vec![] } else { vec![tag_id(i - 1)] }));
    assert_eq!(canonical_operation_order(chain).unwrap().len(), 50_000);
}

#[test]
fn an_unknown_self_or_repeated_operation_is_named() {
    let (a, b) = (tag_id(1), tag_id(2));
    assert!(matches!(
        canonical_operation_order([(a.clone(), vec![b.clone()])]),
        Err(ReleaseIntentError::UnknownPrerequisite { .. })
    ));
    assert!(matches!(
        canonical_operation_order([(a.clone(), vec![a.clone()])]),
        Err(ReleaseIntentError::SelfPrerequisite { .. })
    ));
    assert!(matches!(
        canonical_operation_order([(a.clone(), vec![]), (a, vec![])]),
        Err(ReleaseIntentError::DuplicateOperation { .. })
    ));
}

#[test]
fn durable_intent_wire_rejects_forged_digest_unknown_fields_and_invalid_dag() {
    let operation = ReleaseOperation::registry_publish(
        ReleasePackageId::parse("cargo/callisto-model").unwrap(),
        Version::semver(1, 2, 3),
        registry_binding("crates-io"),
        vec![],
    )
    .unwrap();
    let intent = test_intent(
        ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("d".repeat(40)).unwrap(), vec![]),
        vec![operation],
    )
    .unwrap();
    let value = serde_json::to_value(intent).unwrap();

    let mut forged_digest = value.clone();
    forged_digest["digest"] = serde_json::Value::String("0".repeat(64));
    assert!(serde_json::from_value::<ReleaseIntentV1>(forged_digest).is_err());

    let mut unknown = value.clone();
    unknown["unexpected"] = serde_json::Value::Bool(true);
    assert!(serde_json::from_value::<ReleaseIntentV1>(unknown).is_err());

    let mut bad_registry = value;
    bad_registry["operations"][0]["id"]["role"]["registryKey"] =
        serde_json::Value::String("https://token@example.test/registry".to_string());
    assert!(serde_json::from_value::<ReleaseIntentV1>(bad_registry).is_err());
}

#[test]
fn an_intent_reports_a_noncanonical_or_unsupported_snapshot_by_its_own_code() {
    let operation = ReleaseOperation::tag(
        ReleasePackageId::parse("cargo/alpha").unwrap(),
        Version::semver(1, 0, 0),
        vec![],
    )
    .unwrap();
    let input = |name: &str, fingerprint: char| ReleasePackageInputV1 {
        package: ReleasePackageId::parse(name).unwrap(),
        fingerprint: SemanticInputDigest::parse(&fingerprint.to_string().repeat(64)).unwrap(),
    };
    let intent = test_intent(
        ReleaseInputSnapshotV1::new(
            SourceIdentity::git_commit("d".repeat(40)).unwrap(),
            vec![input("cargo/alpha", 'a'), input("cargo/zeta", 'b')],
        ),
        vec![operation],
    )
    .unwrap();
    let value = serde_json::to_value(intent).unwrap();
    let decode = |value: serde_json::Value| {
        ReleaseIntentV1::from_wire(serde_json::from_value::<ReleaseIntentV1Wire>(value).unwrap())
    };

    let mut reordered = value.clone();
    reordered["snapshot"]["packages"].as_array_mut().unwrap().reverse();
    assert_eq!(decode(reordered), Err(ReleaseIntentError::PackagesNotCanonical));

    let mut repeated = value.clone();
    repeated["snapshot"]["packages"][1]["package"] = serde_json::Value::String("cargo/alpha".to_string());
    assert_eq!(decode(repeated), Err(ReleaseIntentError::PackagesNotCanonical));

    let mut unsupported = value;
    unsupported["snapshot"]["schemaVersion"] = serde_json::Value::from(255);
    assert!(matches!(
        decode(unsupported),
        Err(ReleaseIntentError::UnsupportedSchemaVersion {
            type_name: "release intent snapshot",
            found: 255,
            ..
        })
    ));
}
