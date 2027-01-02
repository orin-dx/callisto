use super::*;

#[test]
fn resolve_native_with_fallback_returns_none_on_single_cross_ecosystem_candidate() {
    let mut index = IdentityIndex::default();
    let cargo_serde = PackageId::bare("serde").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "serde"), cargo_serde);
    let mut diagnostics = Vec::new();
    let result = index.resolve_native_with_fallback(Ecosystem::Npm, "serde", &mut diagnostics);
    assert!(
        result.is_none(),
        "a same-ecosystem miss must never silently fall back to a cross-ecosystem match"
    );
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, callisto_model::DiagnosticCode::UnknownPackage);
    assert_eq!(diagnostics[0].severity, callisto_model::DiagnosticSeverity::Warning);
}

#[test]
fn resolve_native_with_fallback_returns_none_and_one_diagnostic_for_two_candidates() {
    let mut index = IdentityIndex::default();
    index.native_mut().insert(
        NativeName::new(Ecosystem::Cargo, "ambiguous-lib"),
        PackageId::bare("ambiguous-lib").unwrap(),
    );
    index.native_mut().insert(
        NativeName::new(Ecosystem::Pypi, "ambiguous-lib"),
        PackageId::prefixed(Ecosystem::Pypi, "ambiguous-lib").unwrap(),
    );
    let mut diagnostics = Vec::new();
    let result = index.resolve_native_with_fallback(Ecosystem::Npm, "ambiguous-lib", &mut diagnostics);
    assert!(result.is_none());
    assert_eq!(diagnostics.len(), 1, "exactly one diagnostic, not zero and not two");
    assert!(
        diagnostics[0].message.contains("cargo/ambiguous-lib") && diagnostics[0].message.contains("pypi/ambiguous-lib")
    );
}

#[test]
fn resolve_miss_suggests_close_names_and_otherwise_lists_the_packages() {
    let mut index = IdentityIndex::default();
    for name in ["lib", "lab-core", "unrelated"] {
        let id = PackageId::prefixed(Ecosystem::Cargo, name).unwrap();
        index.native_mut().insert(NativeName::new(Ecosystem::Cargo, name), id);
    }
    let GraphError::UnknownPackage { hint, .. } = index.resolve("cargo/lib2").unwrap_err() else {
        panic!("expected E102");
    };
    assert_eq!(hint, "\ndid you mean `cargo/lib`?");
    let GraphError::UnknownPackage { hint, .. } = index.resolve("cargo/zzzzzz").unwrap_err() else {
        panic!("expected E102");
    };
    assert_eq!(
        hint,
        "\nWorkspace packages: `cargo/lab-core`, `cargo/lib`, `cargo/unrelated`."
    );
}

#[test]
fn resolve_miss_lists_at_most_five_packages_and_counts_the_rest() {
    let mut index = IdentityIndex::default();
    for name in ["a1", "a2", "a3", "a4", "a5", "a6", "a7"] {
        let id = PackageId::prefixed(Ecosystem::Cargo, name).unwrap();
        index.native_mut().insert(NativeName::new(Ecosystem::Cargo, name), id);
    }
    let GraphError::UnknownPackage { hint, .. } = index.resolve("cargo/zzzzzz").unwrap_err() else {
        panic!("expected E102");
    };
    assert_eq!(
        hint,
        "\nWorkspace packages: `cargo/a1`, `cargo/a2`, `cargo/a3`, `cargo/a4`, `cargo/a5` and 2 more."
    );
}

#[test]
fn resolve_qualified_selector_is_exact_and_misses_report_e102() {
    let mut index = IdentityIndex::default();
    let npm_only = PackageId::bare("foo").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Npm, "foo"), npm_only.clone());

    // repro/ws-qual: `cargo/foo` must not select the npm-only `foo`.
    let err = index.resolve("cargo/foo").unwrap_err();
    assert!(
        matches!(err, GraphError::UnknownPackage { .. }),
        "expected E102, got {err:?}"
    );

    assert_eq!(index.resolve("npm/foo").unwrap(), npm_only);
    let err = index.resolve("npm:foo").unwrap_err();
    assert!(
        matches!(&err, GraphError::Config(ConfigError::ColonReference { canonical, .. }) if canonical == "npm/foo"),
        "the colon form must be rejected with the slash form named, got {err:?}"
    );
}

#[test]
fn resolve_bare_selector_finds_a_dual_manifest_packages_non_primary_name() {
    // repro/ws-native: a Cargo+npm package keyed by its Cargo name must
    // still resolve by its npm manifest's own (different) name.
    let mut index = IdentityIndex::default();
    let owner = PackageId::bare("x-core").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "x-core"), owner.clone());
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Npm, "@x/core"), owner.clone());

    assert_eq!(index.resolve("@x/core").unwrap(), owner);
    assert_eq!(index.resolve("x-core").unwrap(), owner);
}

#[test]
fn resolve_bare_selector_ambiguous_across_ecosystems_reports_e103() {
    let mut index = IdentityIndex::default();
    let cargo_foo = PackageId::bare("foo").unwrap();
    let npm_foo = PackageId::prefixed(Ecosystem::Npm, "foo").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "foo"), cargo_foo.clone());
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Npm, "foo"), npm_foo.clone());

    let err = index.resolve("foo").unwrap_err();
    match err {
        GraphError::AmbiguousName { name, candidates } => {
            assert_eq!(name, "foo");
            assert_eq!(candidates.len(), 2);
            assert!(candidates.contains(&cargo_foo));
            assert!(candidates.contains(&npm_foo));
        }
        other => panic!("expected AmbiguousName (E103), got {other:?}"),
    }
}

#[test]
fn identifies_rejects_a_same_named_package_in_a_different_ecosystem() {
    let mut index = IdentityIndex::default();
    let cargo_foo = PackageId::bare("foo").unwrap();
    let npm_foo = PackageId::prefixed(Ecosystem::Npm, "foo").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "foo"), cargo_foo.clone());
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Npm, "foo"), npm_foo.clone());

    let selector = PackageId::prefixed(Ecosystem::Cargo, "foo").unwrap();
    assert!(index.identifies(&selector, &cargo_foo));
    assert!(!index.identifies(&selector, &npm_foo));
}

#[test]
fn a_selector_resolves_through_the_registry_equivalence_of_the_name() {
    let mut index = IdentityIndex::default();
    let pypi = PackageId::bare("my-pkg").unwrap();
    let cargo = PackageId::bare("serde-json").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Pypi, "My_Pkg"), pypi.clone());
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "serde-json"), cargo.clone());
    assert_eq!(index.resolve("pypi/my.pkg").expect("pypi equivalent"), pypi);
    assert_eq!(index.resolve("cargo/Serde_Json").expect("cargo equivalent"), cargo);
    assert_eq!(index.native_name(&pypi, Ecosystem::Pypi), Some("My_Pkg"));
}

#[test]
fn resolve_native_with_fallback_lists_the_candidates_own_native_name_not_the_primary_name() {
    // The diagnostic must say "pypi/foo-py" (the pyproject name), not the Cargo primary name "pypi/foo".
    let mut index = IdentityIndex::default();
    let owner = PackageId::bare("foo").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "foo"), owner.clone());
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Pypi, "foo-py"), owner);
    let mut diagnostics = Vec::new();
    index.resolve_native_with_fallback(Ecosystem::Npm, "foo-py", &mut diagnostics);
    assert_eq!(diagnostics.len(), 1);
    assert!(
        diagnostics[0].message.contains("pypi/foo-py"),
        "expected the candidate's own native name in the message, got: {}",
        diagnostics[0].message
    );
    assert!(
        !diagnostics[0].message.contains("pypi/foo)") && !diagnostics[0].message.contains("pypi/foo,"),
        "must not list the owner's unrelated primary name, got: {}",
        diagnostics[0].message
    );
}

#[test]
fn python_native_lookup_normalizes_names_without_changing_registered_names() {
    let mut index = IdentityIndex::default();
    let owner = PackageId::bare("My..Lib").unwrap();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Pypi, "My..Lib"), owner.clone());
    index.native_mut().insert(
        NativeName::new(Ecosystem::Cargo, "my_lib"),
        PackageId::bare("cargo-owner").unwrap(),
    );

    for name in ["my-lib", "my_lib", "MY.LIB", "my-._lib"] {
        let mut diagnostics = Vec::new();
        assert_eq!(
            index.resolve_native_with_fallback(Ecosystem::Pypi, name, &mut diagnostics),
            Some(&owner)
        );
        assert!(diagnostics.is_empty());
    }
    assert_eq!(index.native_name(&owner, Ecosystem::Pypi), Some("My..Lib"));
    assert!(index
        .native()
        .contains_key(&NativeName::new(Ecosystem::Pypi, "My..Lib")));
}

#[test]
fn native_lookup_applies_only_the_registrys_own_equivalence() {
    let owner = PackageId::bare("my-lib").unwrap();
    let mut cargo = IdentityIndex::default();
    cargo
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "my-lib"), owner.clone());
    let mut diagnostics = Vec::new();
    assert!(cargo
        .resolve_native_with_fallback(Ecosystem::Cargo, "My_Lib", &mut diagnostics)
        .is_some());
    assert!(cargo
        .resolve_native_with_fallback(Ecosystem::Cargo, "my.lib", &mut diagnostics)
        .is_none());

    let mut npm = IdentityIndex::default();
    npm.native_mut()
        .insert(NativeName::new(Ecosystem::Npm, "my-lib"), owner);
    for name in ["my_lib", "MY-LIB", "my.lib"] {
        let mut diagnostics = Vec::new();
        assert!(npm
            .resolve_native_with_fallback(Ecosystem::Npm, name, &mut diagnostics)
            .is_none());
        assert!(diagnostics.is_empty());
    }
}

/// Lookups by package use a view built from the name maps, which must follow later changes to them.
#[test]
fn lookups_by_package_follow_changes_to_the_name_maps() {
    let owner = PackageId::parse("dual").unwrap();
    let other = PackageId::parse("other").unwrap();
    let mut index = IdentityIndex::default();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "dual"), owner.clone());
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Npm, "@scope/dual"), owner.clone());
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "other"), other.clone());

    assert_eq!(index.native_name(&owner, Ecosystem::Npm), Some("@scope/dual"));
    assert_eq!(
        index.native_names(&owner).collect::<Vec<_>>(),
        vec![(Ecosystem::Cargo, "dual"), (Ecosystem::Npm, "@scope/dual")]
    );
    assert_eq!(index.native_name(&other, Ecosystem::Npm), None);

    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Npm, "other-js"), other.clone());
    index.platform_mut().insert(
        "@scope/dual-linux".to_string(),
        (
            owner.clone(),
            PathBuf::from("npm/linux/package.json"),
            ManifestRole::Canonical,
        ),
    );

    assert_eq!(index.native_name(&other, Ecosystem::Npm), Some("other-js"));
    assert_eq!(
        index.platforms_of(&owner).collect::<Vec<_>>(),
        vec![("@scope/dual-linux", Path::new("npm/linux/package.json"))]
    );
    assert_eq!(index.platforms_of(&other).count(), 0);
}

#[test]
fn lookups_by_package_follow_a_same_size_overwrite() {
    let first = PackageId::parse("first").unwrap();
    let second = PackageId::parse("second").unwrap();
    let mut index = IdentityIndex::default();
    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "shared"), first.clone());
    assert_eq!(index.native_name(&first, Ecosystem::Cargo), Some("shared"));

    index
        .native_mut()
        .insert(NativeName::new(Ecosystem::Cargo, "shared"), second.clone());
    assert_eq!(index.native_name(&first, Ecosystem::Cargo), None);
    assert_eq!(index.native_name(&second, Ecosystem::Cargo), Some("shared"));
}

#[test]
fn resolve_reports_unknown_package_for_unparseable_selectors() {
    let mut index = IdentityIndex::default();
    index.native_mut().insert(
        NativeName::new(Ecosystem::Cargo, "demo"),
        PackageId::bare("demo").unwrap(),
    );

    for selector in ["-demo", "../escape", "/abs", "cargo/", ""] {
        let err = index.resolve(selector).unwrap_err();
        assert!(
            matches!(&err, GraphError::UnknownPackage { id, .. } if id == selector),
            "selector `{selector}` must fail with UnknownPackage, got: {err:?}"
        );
    }
}
