use super::*;

#[test]
fn validates_manifest_role_and_format() {
    let decl = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml);
    assert!(decl.is_ok());

    let invalid = ManifestDecl::new("Cargo.toml", ManifestRole::Lockfile, ManifestFormat::CargoToml);
    assert!(invalid.is_err());
}

#[test]
fn manifest_decl_new_rejects_lockfile_format_with_non_lockfile_role() {
    // The opposite direction of validates_manifest_role_and_format's
    // check: a genuinely lockfile-shaped format (Cargo.lock) declared
    // under a non-Lockfile role must also be rejected.
    let err = ManifestDecl::new("Cargo.lock", ManifestRole::Canonical, ManifestFormat::CargoLock).unwrap_err();
    assert!(matches!(err, ModelError::InvalidRoleForFormat { .. }));
}

#[test]
fn manifest_decl_new_rejects_platform_role_with_cargo_toml_format() {
    // Platform stubs are package.json/pyproject.toml; Cargo.toml is never a Platform manifest.
    let err = ManifestDecl::new(
        "Cargo.toml",
        ManifestRole::Platform {
            platform: "darwin".to_string(),
            arch: "arm64".to_string(),
            abi: None,
        },
        ManifestFormat::CargoToml,
    )
    .unwrap_err();
    assert!(matches!(err, ModelError::InvalidRoleForFormat { .. }));
}

fn test_package(manifests: Vec<ManifestDecl>, publish_to: Vec<PublishTarget>) -> Package {
    Package {
        id: PackageId::Bare("pkg".to_string()),
        manifests,
        changelog: None,
        release_trigger: ReleaseTrigger::Changeset,
        publish_to,
        tag_template: None,
    }
}

#[test]
fn version_grammar_returns_the_single_canonical_ecosystems_grammar() {
    let cargo = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let pkg = test_package(vec![cargo], vec![]);
    assert_eq!(pkg.version_grammar().unwrap(), VersionGrammar::SemVer);
}

#[test]
fn version_grammar_errors_with_no_canonical_manifest() {
    let pkg = test_package(vec![], vec![]);
    let err = pkg.version_grammar().unwrap_err();
    assert!(matches!(err, ModelError::NoCanonicalManifest { .. }), "got {err:?}");
}

#[test]
fn version_grammar_errors_on_mixed_grammars_across_canonical_manifests() {
    let cargo = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let pypi = ManifestDecl::new("pyproject.toml", ManifestRole::Canonical, ManifestFormat::PyprojectToml).unwrap();
    let pkg = test_package(vec![cargo, pypi], vec![]);

    let err = pkg.version_grammar().unwrap_err();
    assert!(matches!(err, ModelError::MixedVersionGrammars { .. }), "got {err:?}");
}

#[test]
fn mixed_grammars_are_listed_in_a_stable_order() {
    let cargo = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let pypi = ManifestDecl::new("pyproject.toml", ManifestRole::Canonical, ManifestFormat::PyprojectToml).unwrap();
    let pkg = test_package(vec![pypi, cargo], vec![]);

    for _ in 0..16 {
        let Err(ModelError::MixedVersionGrammars { grammars, .. }) = pkg.version_grammar() else {
            panic!("expected E007");
        };
        assert_eq!(grammars, vec![VersionGrammar::SemVer, VersionGrammar::Pep440]);
    }
}

#[test]
fn lockfiles_filters_to_lockfile_role_only() {
    let canonical = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let lockfile = ManifestDecl::new("Cargo.lock", ManifestRole::Lockfile, ManifestFormat::CargoLock).unwrap();
    let pkg = test_package(vec![canonical, lockfile.clone()], vec![]);

    let found: Vec<_> = pkg.lockfiles().collect();
    assert_eq!(found, vec![&lockfile]);
}

#[test]
fn is_release_point_true_when_any_publish_target_is_not_none() {
    let pkg = test_package(vec![], vec![PublishTarget::None, PublishTarget::CratesIo]);
    assert!(pkg.is_release_point());
}

#[test]
fn is_release_point_false_when_all_publish_targets_are_none() {
    let pkg = test_package(vec![], vec![PublishTarget::None]);
    assert!(!pkg.is_release_point());

    let pkg_empty = test_package(vec![], vec![]);
    assert!(!pkg_empty.is_release_point());
}

#[test]
fn is_dual_published_true_with_two_distinct_canonical_ecosystems() {
    let cargo = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let npm = ManifestDecl::new("package.json", ManifestRole::Canonical, ManifestFormat::PackageJson).unwrap();
    let pkg = test_package(vec![cargo, npm], vec![]);

    assert!(pkg.is_dual_published());
}

#[test]
fn is_dual_published_false_with_a_single_canonical_ecosystem() {
    let cargo = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let pkg = test_package(vec![cargo], vec![]);

    assert!(!pkg.is_dual_published());
}

#[test]
fn manifest_format_file_name_covers_every_variant() {
    let cases: &[(ManifestFormat, &str)] = &[
        (ManifestFormat::CargoToml, "Cargo.toml"),
        (ManifestFormat::PackageJson, "package.json"),
        (ManifestFormat::PyprojectToml, "pyproject.toml"),
        (ManifestFormat::SetupCfg, "setup.cfg"),
        (ManifestFormat::CargoLock, "Cargo.lock"),
        (ManifestFormat::PackageLockJson, "package-lock.json"),
        (ManifestFormat::PnpmLockYaml, "pnpm-lock.yaml"),
        (ManifestFormat::YarnLock, "yarn.lock"),
    ];
    for &(format, expected_name) in cases {
        assert_eq!(format.file_name(), expected_name, "file_name mismatch for {format:?}");
    }
}

#[test]
fn manifest_format_from_path_reads_recognized_names_and_rejects_unknown() {
    assert_eq!(
        ManifestFormat::from_path(std::path::Path::new("Cargo.toml")).unwrap(),
        ManifestFormat::CargoToml
    );

    let err = ManifestFormat::from_path(std::path::Path::new("Makefile")).unwrap_err();
    assert!(matches!(err, ModelError::UnknownManifestFormat { .. }));
}
