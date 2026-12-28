use std::collections::BTreeMap;
use std::path::PathBuf;

use callisto_model::{GroupKind, GroupName, ManifestRole, PackageId, Version};

use super::*;
use crate::config::groups::{GroupDef, GroupMember, GroupTable};
use crate::napi::NapiTargetsIndex;
use crate::tags::TagIndex;

/// A graph of fixed packages, for loading what a package's own manifest declares.
struct Packages(Vec<callisto_model::Package>);
impl crate::resolver::DependencyResolver for Packages {
    fn packages(&self) -> impl Iterator<Item = &callisto_model::Package> {
        self.0.iter()
    }
    fn dependencies_of(&self, _id: &PackageId) -> impl Iterator<Item = &callisto_model::DepEdge> {
        std::iter::empty()
    }
    fn dependents_of(&self, _id: &PackageId) -> impl Iterator<Item = &callisto_model::DepEdge> {
        std::iter::empty()
    }
    fn diagnostics(&self) -> &[callisto_model::Diagnostic] {
        &[]
    }
}

#[test]
fn pre_mutation_checks_calls_napi_drift_for_napi_groups() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();

    let group_name = GroupName("my-lib".to_string());
    let pkg_id = PackageId::bare("my-lib").unwrap();

    // One platform member with a known triple (darwin/arm64 → aarch64-apple-darwin).
    // We do NOT create a platform manifest on disk, so the only diagnostic emitted
    // should be NapiTargetAddedNotInMembers (declared triple not in members).
    let platform_role = ManifestRole::Platform {
        platform: "linux".to_string(),
        arch: "x64".to_string(),
        abi: Some("gnu".to_string()),
    };

    let group = GroupDef {
        name: group_name.clone(),
        kind: GroupKind::Fixed,
        members: vec![
            GroupMember::Package(pkg_id.clone()),
            GroupMember::PlatformManifest {
                owner: pkg_id.clone(),
                role: platform_role,
                path: PathBuf::from("platform/linux-x64-gnu/package.json"),
                name: "my-lib.linux-x64-gnu".to_string(),
            },
        ],
    };

    let groups = GroupTable::try_from_groups(vec![group], vec![]).unwrap();

    // Build the NapiTargetsIndex from a real package.json file —
    let pkg_dir = root.join("my-lib");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    std::fs::write(
        pkg_dir.join("package.json"),
        r#"{"name":"my-lib","napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();

    let graph = Packages(vec![callisto_model::Package {
        id: pkg_id.clone(),
        manifests: vec![callisto_model::ManifestDecl::new(
            "my-lib/package.json",
            callisto_model::ManifestRole::Canonical,
            callisto_model::ManifestFormat::PackageJson,
        )
        .unwrap()],
        changelog: None,
        release_trigger: callisto_model::ReleaseTrigger::Changeset,
        publish_to: Vec::new(),
        tag_template: None,
    }]);
    let napi = NapiTargetsIndex::load(&groups, root, &graph).expect("load");

    let base: BTreeMap<PackageId, Version> = BTreeMap::new();

    let outcome = pre_mutation_checks(&groups, &base, &TagIndex::empty(), &napi, root).expect("pre_mutation_checks");

    assert!(
        !outcome.diagnostics.is_empty(),
        "expected at least one napi_drift diagnostic"
    );
}

/// A fixed group's alignment base is the highest on-disk member version, not a hardcoded `0.0.0`.
#[test]
fn fixed_group_target_base_is_highest_ondisk_not_zero() {
    let pkg_core = PackageId::bare("core").unwrap();
    let pkg_app = PackageId::bare("app").unwrap();
    let group = GroupName("g".to_string());

    let mut base = BTreeMap::new();
    base.insert(pkg_core.clone(), Version::semver(1, 0, 0));
    base.insert(pkg_app.clone(), Version::semver(0, 5, 0));

    let live_members = vec![pkg_core.clone(), pkg_app.clone()];
    let target = fixed_group_target(&group, &live_members, &base, Severity::Minor, None).expect("must compute");

    assert_eq!(
        target.render(),
        "1.1.0",
        "the base must be the highest on-disk member version (1.0.0), not 0.0.0"
    );
}

/// Fixed-group alignment must honor the base version's own grammar, not always bump as SemVer.
#[test]
fn fixed_group_target_honors_pep440_grammar() {
    let pkg = PackageId::bare("pya").unwrap();
    let group = GroupName("g".to_string());

    let mut base = BTreeMap::new();
    base.insert(
        pkg.clone(),
        Version::parse("1.0.0", callisto_model::VersionGrammar::Pep440).unwrap(),
    );
    let live_members = vec![pkg.clone()];
    let target = fixed_group_target(&group, &live_members, &base, Severity::Minor, None)
        .expect("PEP 440 base must not error as NotSemVer");

    assert_eq!(target.render(), "1.1.0");
}

/// Fixed-group alignment must honor pre-release mode via `pre.json`'s `initialVersions`, not finalize to stable.
#[test]
fn fixed_group_target_honors_pre_mode() {
    let pkg = PackageId::bare("core").unwrap();
    let group = GroupName("g".to_string());

    let mut base = BTreeMap::new();
    base.insert(pkg.clone(), Version::semver(1, 0, 0));
    let live_members = vec![pkg.clone()];

    let mut initial_versions = indexmap::IndexMap::new();
    initial_versions.insert("core".to_string(), Version::semver(1, 0, 0));
    let pre = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        initial_versions,
        Vec::new(),
    );

    let target = fixed_group_target(&group, &live_members, &base, Severity::Minor, Some(&pre))
        .expect("must compute a pre-release target");

    assert_eq!(
        target.render(),
        "1.1.0-beta.0",
        "pre mode must produce a pre-release target, not a stable 1.1.0"
    );
}

/// A lower severity than the live prerelease carries must not downgrade it.
#[test]
fn versioned_bump_in_pre_mode_never_lands_behind_the_live_version() {
    let pkg = PackageId::bare("core").unwrap();
    let mut initial_versions = indexmap::IndexMap::new();
    initial_versions.insert("core".to_string(), Version::semver(1, 0, 0));
    let pre = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        initial_versions,
        Vec::new(),
    );
    let live = Version::parse("1.1.0-beta.0", callisto_model::VersionGrammar::SemVer).unwrap();

    let next = versioned_bump(&pkg, &Version::semver(1, 0, 0), &live, Severity::Patch, Some(&pre)).unwrap();

    assert_eq!(next.render(), "1.1.0-beta.1");
}

#[test]
fn group_target_aligns_linked_members_on_highest_live_prerelease_counter() {
    let pkg_a = PackageId::bare("a").unwrap();
    let pkg_b = PackageId::bare("b").unwrap();
    let group = GroupName("linked".to_string());

    let mut base = BTreeMap::new();
    base.insert(
        pkg_a.clone(),
        Version::parse("1.1.0-beta.0", callisto_model::VersionGrammar::SemVer).unwrap(),
    );
    base.insert(pkg_b.clone(), Version::semver(1, 0, 0));

    let mut initial_versions = indexmap::IndexMap::new();
    initial_versions.insert("a".to_string(), Version::semver(1, 0, 0));
    initial_versions.insert("b".to_string(), Version::semver(1, 0, 0));
    let pre = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        initial_versions,
        Vec::new(),
    );

    let members = vec![pkg_a, pkg_b];
    let target = group_target(&group, &members, &base, Severity::Minor, Some(&pre)).unwrap();
    assert_eq!(target.render(), "1.1.0-beta.1");
}
