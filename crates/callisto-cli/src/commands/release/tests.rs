#[test]
fn parse_release_selection_rejects_the_colon_form_and_names_the_slash_form() {
    let err = super::parse_release_selection("cargo:pkg").unwrap_err();
    let rendered = format!("{err:?}");
    assert!(
        rendered.contains("ColonReference") && rendered.contains("cargo/pkg"),
        "{rendered}"
    );
    assert!(super::parse_release_selection("cargo/pkg").is_ok());
}

#[test]
fn parse_release_selection_rejects_a_bare_name() {
    let err = super::parse_release_selection("pkg").unwrap_err();
    assert!(matches!(err, CliError::ReleasePackageInvalid { .. }));
}

use callisto_model::{
    RegistryBindingDigest, RegistryBindingId, ReleaseDecisionEntry, ReleaseDecisionV1, ReleaseInclusionReason,
    ReleaseInputSnapshotV1, ReleaseOperation, ReleasePackageId, ReleasePackageInputV1, SemanticInputDigest,
    SourceIdentity, Version, VersionGrammar,
};
use miette::Diagnostic as _;

use super::*;

fn sample() -> ReleaseIntentV1 {
    let package = ReleasePackageId::new(callisto_model::Ecosystem::Cargo, "demo").unwrap();
    let version = Version::parse("1.0.0", VersionGrammar::SemVer).unwrap();
    let binding = RegistryBindingId::new("crates-io", RegistryBindingDigest::parse(&"a".repeat(64)).unwrap()).unwrap();
    let publish = ReleaseOperation::registry_publish(package.clone(), version.clone(), binding, vec![]).unwrap();
    let tag = ReleaseOperation::tag(package.clone(), version.clone(), vec![publish.id().clone()]).unwrap();
    let release = ReleaseOperation::forge_release(package.clone(), version.clone(), vec![tag.id().clone()]).unwrap();
    let published =
        ReleaseOperation::forge_publish(package.clone(), version.clone(), vec![release.id().clone()]).unwrap();
    let operations = vec![publish, tag, release, published];
    let decision = ReleaseDecisionV1::new(vec![ReleaseDecisionEntry {
        package: package.clone(),
        target_version: version,
        reasons: vec![ReleaseInclusionReason::UnreleasedVersion],
    }])
    .unwrap();
    let snapshot = ReleaseInputSnapshotV1::new(
        SourceIdentity::GitCommit {
            sha: callisto_model::CommitSha::parse(&"b".repeat(40)).unwrap(),
        },
        vec![ReleasePackageInputV1 {
            package,
            fingerprint: SemanticInputDigest::parse(&"c".repeat(64)).unwrap(),
        }],
    )
    .unwrap();
    ReleaseIntentV1::new(decision, snapshot, operations, vec![]).unwrap()
}

/// A persisted intent file whose operations were hand-edited into an invalid DAG
/// (here, a duplicate operation id) must surface the domain-specific `ReleaseIntentError`
/// code, not the generic `E236` a `serde` string error would report.
#[test]
fn read_intent_preserves_the_typed_release_intent_error_code() {
    let mut value = serde_json::to_value(sample()).expect("intent serializes");
    let operations = value["operations"].as_array().expect("operations array").clone();
    let duplicate = operations[0].clone();
    value["operations"]
        .as_array_mut()
        .expect("operations array")
        .push(duplicate);

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("intent.json");
    std::fs::write(&path, serde_json::to_string(&value).expect("json")).expect("write intent");

    let err = read_intent(&path).expect_err("duplicate operation must be rejected");
    assert!(
        matches!(
            err,
            CliError::ReleaseIntent(callisto_model::ReleaseIntentError::DuplicateOperation { .. })
        ),
        "{err:?}"
    );
    assert_eq!(err.code().map(|c| c.to_string()), Some("E290".to_string()));
}

#[test]
fn plan_text_lists_each_package_version_and_operation() {
    let intent = sample();
    let text = render_release_plan(&intent, false);
    assert!(text.starts_with("Release plan:\n"), "{text}");
    for entry in intent.decision().entries() {
        assert!(
            text.contains(&format!("  {} {}\n", entry.package, entry.target_version)),
            "{text}"
        );
    }
    assert_eq!(text.matches("    - ").count(), intent.operations().len(), "{text}");
}

/// A registry publish step names the registry's display name
/// (`crates.io`), not its wire key (`crates-io`).
#[test]
fn plan_text_names_registries_by_display_name_not_wire_key() {
    let intent = sample();
    let text = render_release_plan(&intent, false);
    assert!(text.contains("publish to crates.io"), "{text}");
    assert!(!text.contains("crates-io"), "{text}");
}

/// `use_color: true` renders the release plan as a box-drawing table.
#[test]
fn plan_text_with_color_renders_box_drawing_table() {
    let intent = sample();
    let text = render_release_plan(&intent, true);
    assert!(text.starts_with("Release plan:\n"), "{text}");
    assert!(text.contains('\u{2502}'), "expected a box-drawing char in:\n{text}");
    for entry in intent.decision().entries() {
        assert!(text.contains(&entry.package.to_string()), "{text}");
    }
}

/// `use_color: false` never emits box-drawing characters.
#[test]
fn plan_text_without_color_has_no_box_drawing_chars() {
    let intent = sample();
    let text = render_release_plan(&intent, false);
    assert!(!text.chars().any(|c| ('\u{2500}'..='\u{257F}').contains(&c)), "{text}");
}
