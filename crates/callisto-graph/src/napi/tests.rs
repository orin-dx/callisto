use std::path::PathBuf;

use callisto_model::{DiagnosticCode, GroupKind, GroupName, ManifestRole, PackageId};

use super::*;
use crate::config::groups::{GroupDef, GroupMember, GroupTable};

const KNOWN_TRIPLES: &[&str] = &[
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-gnu",
    "aarch64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
    "i686-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "armv7-unknown-linux-gnueabihf",
    "x86_64-unknown-freebsd",
    "aarch64-linux-android",
    "armv7-linux-androideabi",
    "riscv64gc-unknown-linux-gnu",
    "powerpc64le-unknown-linux-gnu",
    "s390x-unknown-linux-gnu",
    "wasm32-wasip1",
    "wasm32-unknown-unknown",
];

#[test]
fn triple_to_role_known_triples_round_trip() {
    for &t in KNOWN_TRIPLES {
        let role = triple_to_role(t).unwrap_or_else(|| panic!("triple_to_role returned None for known triple `{t}`"));
        let back =
            role_to_triple(&role).unwrap_or_else(|| panic!("role_to_triple returned None for role derived from `{t}`"));
        assert_eq!(back, t, "round-trip failed for `{t}`: role_to_triple produced `{back}`");
    }
}

#[test]
fn triple_to_role_unknown_returns_none() {
    assert!(
        triple_to_role("x86_64-unknown-openbsd").is_none(),
        "expected None for unrecognized triple"
    );
}

fn make_platform_role(platform: &str, arch: &str, abi: Option<&str>) -> ManifestRole {
    ManifestRole::Platform {
        platform: platform.to_string(),
        arch: arch.to_string(),
        abi: abi.map(str::to_string),
    }
}

fn make_group(name: &str, main_pkg: &str, platform_members: Vec<(&str, ManifestRole, PathBuf)>) -> GroupDef {
    let mut members = vec![GroupMember::Package(PackageId::bare(main_pkg).unwrap())];
    for (pm_name, role, path) in platform_members {
        members.push(GroupMember::PlatformManifest {
            owner: PackageId::bare(main_pkg).unwrap(),
            role,
            path,
            name: pm_name.to_string(),
        });
    }
    GroupDef {
        name: GroupName(name.to_string()),
        kind: GroupKind::Fixed,
        members,
    }
}

/// A graph of fixed packages, so `load` can find each package's own manifest.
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

fn npm_package(id: &str, manifest: &str) -> callisto_model::Package {
    callisto_model::Package {
        id: PackageId::parse(id).unwrap(),
        manifests: vec![callisto_model::ManifestDecl::new(
            manifest,
            ManifestRole::Canonical,
            callisto_model::ManifestFormat::PackageJson,
        )
        .unwrap()],
        changelog: None,
        release_trigger: callisto_model::ReleaseTrigger::Changeset,
        publish_to: Vec::new(),
        tag_template: None,
    }
}

/// The main package's manifest is found through the graph, not guessed as `<root>/<name>/package.json`: a scoped
/// name, or a package that does not sit at the root, still has its `napi.targets` read.
#[test]
fn napi_targets_index_loads_targets_from_the_packages_own_manifest() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let pkg_dir = root.join("packages/native");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    std::fs::write(
        pkg_dir.join("package.json"),
        r#"{"name":"@acme/native","napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();

    let group_name = GroupName("native-group".to_string());
    let group = GroupDef {
        name: group_name.clone(),
        kind: GroupKind::Fixed,
        members: vec![GroupMember::Package(PackageId::parse("@acme/native").unwrap())],
    };
    let groups = GroupTable::try_from_groups(vec![group], vec![]).unwrap();
    let graph = Packages(vec![npm_package("@acme/native", "packages/native/package.json")]);

    let index = NapiTargetsIndex::load(&groups, root, &graph).expect("load should succeed");
    let declared = index
        .declared_for(&group_name)
        .expect("declared_for should return Some");
    assert_eq!(declared, &["aarch64-apple-darwin"]);
}

#[test]
fn napi_targets_index_strips_utf8_bom_before_parsing_package_json() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let pkg_dir = root.join("packages/native");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    std::fs::write(
        pkg_dir.join("package.json"),
        "\u{FEFF}{\"name\":\"@acme/native\",\"napi\":{\"targets\":[\"x86_64-unknown-linux-gnu\"]}}",
    )
    .unwrap();

    let group_name = GroupName("native-group".to_string());
    let group = GroupDef {
        name: group_name.clone(),
        kind: GroupKind::Fixed,
        members: vec![GroupMember::Package(PackageId::parse("@acme/native").unwrap())],
    };
    let groups = GroupTable::try_from_groups(vec![group], vec![]).unwrap();
    let graph = Packages(vec![npm_package("@acme/native", "packages/native/package.json")]);

    let index = NapiTargetsIndex::load(&groups, root, &graph).expect("load should tolerate UTF-8 BOM");
    let declared = index
        .declared_for(&group_name)
        .expect("declared_for should return Some");
    assert_eq!(declared, &["x86_64-unknown-linux-gnu"]);
}

/// A group whose main package is not in the graph declares nothing, as before.
#[test]
fn napi_targets_index_skips_a_main_package_the_graph_does_not_have() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let group = GroupDef {
        name: GroupName("g".to_string()),
        kind: GroupKind::Fixed,
        members: vec![GroupMember::Package(PackageId::bare("absent").unwrap())],
    };
    let groups = GroupTable::try_from_groups(vec![group], vec![]).unwrap();
    let index = NapiTargetsIndex::load(&groups, tmp.path(), &Packages(Vec::new())).unwrap();
    assert!(index.declared_for(&GroupName("g".to_string())).is_none());
}

#[test]
fn napi_drift_no_drift_produces_no_diagnostics() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();

    // Create a platform manifest file on disk.
    let pm_path = PathBuf::from("platform/darwin-arm64/package.json");
    let abs_pm = root.join(&pm_path);
    std::fs::create_dir_all(abs_pm.parent().unwrap()).unwrap();
    std::fs::write(&abs_pm, r#"{"name":"my-lib-darwin-arm64"}"#).unwrap();

    let group = make_group(
        "my-lib",
        "my-lib",
        vec![(
            "my-lib.darwin-arm64",
            make_platform_role("darwin", "arm64", None),
            pm_path,
        )],
    );

    let declared = vec!["aarch64-apple-darwin".to_string()];
    let diags = napi_drift(&group, &declared, root);
    assert!(
        diags.is_empty(),
        "expected no diagnostics for matching declared and members, got: {diags:?}"
    );
}

#[test]
fn napi_drift_added_target_produces_added_diagnostic() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();

    // Group has no platform members for this triple.
    let group = make_group("my-lib", "my-lib", vec![]);

    let declared = vec!["aarch64-apple-darwin".to_string()];
    let diags = napi_drift(&group, &declared, root);
    assert_eq!(diags.len(), 1, "expected one diagnostic, got: {diags:?}");
    assert_eq!(
        diags[0].code,
        DiagnosticCode::NapiTargetAddedNotInMembers,
        "expected NapiTargetAddedNotInMembers"
    );
}

#[test]
fn napi_drift_removed_target_with_file_produces_removed_diagnostic() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();

    // Member triple exists in group but NOT in declared.
    let pm_path = PathBuf::from("platform/darwin-arm64/package.json");
    let abs_pm = root.join(&pm_path);
    std::fs::create_dir_all(abs_pm.parent().unwrap()).unwrap();
    std::fs::write(&abs_pm, r#"{"name":"my-lib-darwin-arm64"}"#).unwrap();

    let group = make_group(
        "my-lib",
        "my-lib",
        vec![(
            "my-lib.darwin-arm64",
            make_platform_role("darwin", "arm64", None),
            pm_path,
        )],
    );

    // declared is empty — the member triple is "removed"
    let declared: Vec<String> = vec![];
    let diags = napi_drift(&group, &declared, root);
    assert_eq!(diags.len(), 1, "expected one diagnostic, got: {diags:?}");
    assert_eq!(
        diags[0].code,
        DiagnosticCode::NapiTargetRemovedStillOnDisk,
        "expected NapiTargetRemovedStillOnDisk"
    );
}
