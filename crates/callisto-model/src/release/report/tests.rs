use crate::Ecosystem;

use super::super::test_support::test_intent;
use super::*;
use crate::release::*;

#[test]
fn the_package_cargo_report_carries_the_shared_schema_version_and_the_crates() {
    use crate::report::Report;
    let report = ReleasePackageCargoReport {
        built: vec!["a".to_owned()],
    };
    assert_eq!(report.schema_version(), crate::SCHEMA_VERSION);
    assert!(report.diagnostics().is_empty());
    assert_eq!(ReleasePackageCargoReport::COMMAND, "release package-cargo");
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::json!({"built": ["a"]})
    );
}

#[test]
fn the_pack_npm_report_carries_the_shared_schema_version_and_the_built_packages() {
    use crate::report::Report;
    let report = ReleasePackNpmReport {
        built: vec!["@s/cli".to_owned()],
    };
    assert_eq!(report.schema_version(), crate::SCHEMA_VERSION);
    assert!(report.diagnostics().is_empty());
    assert_eq!(ReleasePackNpmReport::COMMAND, "release pack-npm");
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::json!({"built": ["@s/cli"]})
    );
}

/// `ReleasePlanReport` must flatten `ReleaseIntentV1`'s own fields (not nest them
/// under an `intent` key) and add a `diagnostics` array only when non-empty --
/// the one JSON envelope `output::emit_report` gives every command alike.
#[test]
fn release_plan_report_flattens_intent_and_omits_empty_diagnostics() {
    let package = ReleasePackageId::new(Ecosystem::Cargo, "demo").unwrap();
    let version = Version::semver(1, 0, 0);
    let tag = ReleaseOperation::tag(package, version, vec![]).unwrap();
    let intent = test_intent(
        Ok(ReleaseInputSnapshotV1::new(SourceIdentity::git_commit("a".repeat(40)).unwrap(), vec![]).unwrap()),
        vec![tag],
    )
    .unwrap();
    let report = ReleasePlanReport {
        intent: intent.clone(),
        diagnostics: Vec::new(),
    };

    let value = serde_json::to_value(&report).unwrap();
    assert_eq!(value["digest"], serde_json::to_value(intent.digest()).unwrap());
    assert!(value.get("intent").is_none(), "must flatten, not nest: {value}");
    assert!(
        value.get("diagnostics").is_none(),
        "empty diagnostics must be omitted: {value}"
    );
    assert_eq!(
        crate::report::Report::schema_version(&report),
        u32::from(ReleaseIntentV1::SCHEMA_VERSION)
    );
}
