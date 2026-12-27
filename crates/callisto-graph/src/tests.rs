use super::*;
use callisto_model::format::PreState;
use callisto_model::Ecosystem;

fn prefixed(ecosystem: Ecosystem, name: &str) -> PackageId {
    PackageId::prefixed(ecosystem, name).unwrap()
}

#[test]
fn same_named_packages_in_two_ecosystems_keep_separate_baselines() {
    let cargo = prefixed(Ecosystem::Cargo, "foo");
    let npm = prefixed(Ecosystem::Npm, "foo");
    let pre = PreState::entering(
        "beta",
        [
            (pre_json_key(&cargo), Version::semver(1, 0, 0)),
            (pre_json_key(&npm), Version::semver(2, 0, 0)),
        ],
    );
    assert_eq!(pre_initial_version(&pre, &cargo), Some(&Version::semver(1, 0, 0)));
    assert_eq!(pre_initial_version(&pre, &npm), Some(&Version::semver(2, 0, 0)));
}
