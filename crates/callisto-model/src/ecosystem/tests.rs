use super::*;

#[test]
fn a_cargo_registry_target_is_named_and_keyed_by_its_registry() {
    let target = PublishTarget::CargoRegistry {
        name: RegistryKey("my-reg".to_owned()),
    };
    assert_eq!(target.config_str(), "my-reg");
    assert_eq!(target.registry_key(), Some(RegistryKey("my-reg".to_owned())));
    assert_eq!(target.ecosystem(), Some(Ecosystem::Cargo));
    assert_eq!(target.registry_override(), None);
}

#[test]
fn a_distribution_filename_splits_into_its_name_and_version() {
    assert_eq!(
        pypi_dist_filename_parts("my_pkg-1.0.0-py3-none-any.whl"),
        Some(("my_pkg", "1.0.0"))
    );
    assert_eq!(
        pypi_dist_filename_parts("my-pkg-1.0.0.tar.gz"),
        Some(("my-pkg", "1.0.0"))
    );
    assert_eq!(pypi_dist_filename_parts("my_pkg-1.0.0.egg"), None);
    assert_eq!(pypi_dist_filename_parts("README.md"), None);
}

#[test]
fn a_distribution_belongs_to_its_package_name_in_any_spelling_and_its_exact_version() {
    let version = Version::parse("1.0.0", VersionGrammar::Pep440).unwrap();
    assert!(pypi_dist_belongs_to(
        "My.Pkg-1.0.0-py3-none-any.whl",
        "my-pkg",
        &version
    ));
    assert!(pypi_dist_belongs_to("my_pkg-1.0.tar.gz", "my-pkg", &version));
    assert!(!pypi_dist_belongs_to("my_pkg-1.0.1.tar.gz", "my-pkg", &version));
    assert!(!pypi_dist_belongs_to("other-1.0.0.tar.gz", "my-pkg", &version));
    assert!(!pypi_dist_belongs_to("README.md", "my-pkg", &version));
}

#[test]
fn an_npm_tarball_is_named_the_way_npm_pack_names_it() {
    let version = Version::parse("1.2.3-beta.1", VersionGrammar::SemVer).unwrap();
    assert_eq!(npm_tarball_filename("left-pad", &version), "left-pad-1.2.3-beta.1.tgz");
    let scoped = npm_tarball_filename("@s/cli", &version);
    assert!(
        scoped.starts_with("s-cli-") && scoped.ends_with("-1.2.3-beta.1.tgz"),
        "{scoped}"
    );
    assert_ne!(
        npm_tarball_filename("@acme/lib", &version),
        npm_tarball_filename("acme-lib", &version)
    );
    assert_ne!(
        npm_tarball_filename("@a/b-c", &version),
        npm_tarball_filename("@a-b/c", &version)
    );
}

#[test]
fn maps_ecosystem_prefixes() {
    assert_eq!(Ecosystem::from_prefix("cargo"), Some(Ecosystem::Cargo));
    assert_eq!(Ecosystem::from_prefix("npm"), Some(Ecosystem::Npm));
    assert_eq!(Ecosystem::Cargo.prefix(), "cargo");
}

#[test]
fn normalize_pypi_package_name_treats_hyphen_underscore_dot_as_equivalent() {
    assert_eq!(normalize_pypi_package_name("my-package"), "my_package");
    assert_eq!(normalize_pypi_package_name("my_package"), "my_package");
    assert_eq!(normalize_pypi_package_name("my.package"), "my_package");
    assert_eq!(normalize_pypi_package_name("My--Package"), "my_package");
    assert_eq!(normalize_pypi_package_name("MY.PACKAGE"), "my_package");
    assert_eq!(normalize_pypi_project_name("My--Package"), "my-package");
    assert_eq!(normalize_pypi_project_name("MY.PACKAGE"), "my-package");
}

#[test]
fn normalize_pypi_package_name_collapses_mixed_runs() {
    assert_eq!(normalize_pypi_package_name("foo-.-bar"), "foo_bar");
    assert_eq!(normalize_pypi_package_name("foo___bar"), "foo_bar");
}

#[test]
fn publish_target_registry_override_extracts_payload_field() {
    assert_eq!(PublishTarget::CratesIo.registry_override(), None);
    assert_eq!(
        PublishTarget::Npm {
            registry: Some("https://npm.example.com".to_string()),
            access: None
        }
        .registry_override(),
        Some("https://npm.example.com")
    );
    assert_eq!(
        PublishTarget::Npm {
            registry: None,
            access: None
        }
        .registry_override(),
        None
    );
    assert_eq!(
        PublishTarget::Pypi {
            index: Some("https://pypi.example.com".to_string())
        }
        .registry_override(),
        Some("https://pypi.example.com")
    );
    assert_eq!(PublishTarget::GitHubRelease.registry_override(), None);
    assert_eq!(PublishTarget::None.registry_override(), None);
}
