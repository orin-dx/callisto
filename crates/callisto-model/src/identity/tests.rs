use std::collections::HashSet;

use super::*;

#[test]
fn native_names_equal_under_their_registry_rules() {
    let name = |ecosystem, text| NativeName::new(ecosystem, text);
    assert_eq!(name(Ecosystem::Pypi, "My_Pkg"), name(Ecosystem::Pypi, "my.pkg"));
    assert_eq!(name(Ecosystem::Cargo, "Foo_Bar"), name(Ecosystem::Cargo, "foo-bar"));
    assert_ne!(name(Ecosystem::Cargo, "foo.bar"), name(Ecosystem::Cargo, "foo-bar"));
    assert_ne!(name(Ecosystem::Npm, "foo_bar"), name(Ecosystem::Npm, "foo-bar"));
    assert_ne!(name(Ecosystem::Npm, "foo-bar"), name(Ecosystem::Cargo, "foo-bar"));
    assert_ne!(name(Ecosystem::Pypi, "foo"), name(Ecosystem::Pypi, "bar"));
}

#[test]
fn a_native_name_keeps_its_spelling_and_hashes_and_orders_by_key() {
    let a = NativeName::new(Ecosystem::Pypi, "My_Pkg");
    let b = NativeName::new(Ecosystem::Pypi, "my-pkg");
    assert_eq!(a.as_str(), "My_Pkg");
    assert_eq!(a.ecosystem(), Ecosystem::Pypi);
    assert_eq!(a.cmp(&b), Ordering::Equal);
    assert_eq!(a.partial_cmp(&b), Some(Ordering::Equal));
    let later = NativeName::new(Ecosystem::Pypi, "zzz");
    assert_eq!(a.partial_cmp(&later), Some(Ordering::Less));
    assert_eq!(later.cmp(&a), Ordering::Greater);
    let set: HashSet<NativeName> = [a, b].into_iter().collect();
    assert_eq!(set.len(), 1);
}

#[test]
fn package_id_schema_describes_bare_and_qualified_strings() {
    for raw in ["foo", "@scope/foo", "cargo/foo", "npm/@scope/foo", "npm:@scope/foo"] {
        let id = PackageId::parse(raw).unwrap();
        assert_string_wire_schema(&id, "PackageId", &id.display_name());
    }
}

#[test]
fn branch_name_keeps_slashes_and_rejects_other_namespaces() {
    let local = BranchName::from_full_ref("refs/heads/release/next\n").unwrap();
    assert_eq!(local.as_str(), "release/next");
    assert_eq!(local.to_string(), "release/next");
    let remote = BranchName::from_remote_ref("refs/remotes/origin/release/next", "origin").unwrap();
    assert_eq!(remote, local);
    assert_eq!(BranchName::from_remote_ref("refs/remotes/upstream/x", "origin"), None);
    assert_eq!(BranchName::from_full_ref("refs/tags/v1"), None);
    assert_eq!(BranchName::from_full_ref("refs/heads/"), None);
    assert_eq!(BranchName::fallback().as_str(), "main");
}

#[test]
fn commit_sha_schema_describes_the_normalized_string() {
    let sha = CommitSha::parse(&format!(" {} ", "A".repeat(40))).unwrap();
    assert_string_wire_schema(&sha, "CommitSha", &"a".repeat(40));
}

#[test]
fn parses_package_ids() {
    assert_eq!(PackageId::parse("foo").unwrap(), PackageId::bare("foo").unwrap());
    assert_eq!(
        PackageId::parse("@myorg/foo").unwrap(),
        PackageId::bare("@myorg/foo").unwrap()
    );
    assert_eq!(
        PackageId::parse("My..Lib").unwrap(),
        PackageId::bare("My..Lib").unwrap()
    );
    assert_eq!(
        PackageId::parse("pypi/My..Lib").unwrap(),
        PackageId::prefixed(Ecosystem::Pypi, "My..Lib").unwrap()
    );
    assert_eq!(
        PackageId::parse("cargo/foo").unwrap(),
        PackageId::prefixed(Ecosystem::Cargo, "foo").unwrap()
    );
    assert_eq!(
        PackageId::parse("npm/@myorg/foo").unwrap(),
        PackageId::prefixed(Ecosystem::Npm, "@myorg/foo").unwrap()
    );
    assert_eq!(
        PackageId::parse("npm:@myorg/foo").unwrap(),
        PackageId::prefixed(Ecosystem::Npm, "@myorg/foo").unwrap()
    );
}

#[test]
fn package_id_rejects_path_traversal() {
    assert!(PackageId::parse("/etc/passwd").is_err(), "must reject leading slashes");

    for input in [
        "..",
        "../../secret",
        "cargo/a..b",
        "npm/a..b",
        "pypi/..",
        "cargo/..",
        "cargo:../x",
        "a\\..\\b",
    ] {
        let dotdot_err = PackageId::parse(input).unwrap_err();
        assert!(
            matches!(dotdot_err, PackageIdParseError::PathTraversal { .. }),
            "expected PathTraversal for `{input}`, got: {dotdot_err:?}"
        );
        assert!(
            dotdot_err.to_string().contains(".."),
            "PathTraversal's message must actually reference the `..` it found, got: {dotdot_err}"
        );
    }
}

/// A leading `-` is not path traversal at all (no `..` anywhere in the
/// input) -- it's rejected because it could be misread as a CLI flag by
/// a shelled-out command downstream. The old shared `PathTraversal`
/// variant's message ("contains path traversal `..`") was factually
/// false for this input; it must get its own variant with an accurate
/// message, for the bare form and both prefixed forms.
#[test]
fn package_id_rejects_leading_hyphen_with_accurate_error() {
    for input in ["-x", "cargo:-x", "cargo/-x"] {
        let err = PackageId::parse(input).unwrap_err();
        assert!(
            matches!(err, PackageIdParseError::LeadingHyphen { .. }),
            "expected LeadingHyphen for `{input}`, got: {err:?}"
        );
        let msg = err.to_string();
        assert!(
            !msg.contains(".."),
            "LeadingHyphen's message must not falsely claim `..` path traversal, got: {msg}"
        );
        assert!(
            msg.contains('-'),
            "LeadingHyphen's message should reference the offending `-`, got: {msg}"
        );
    }
}

#[test]
fn parses_valid_commit_sha() {
    let sha_str = "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0";
    let sha = CommitSha::parse(sha_str).unwrap();
    assert_eq!(sha.as_str(), sha_str);
    assert_eq!(sha.short(), "a1b2c3d");
}

#[test]
fn package_id_constructors_enforce_round_trip_and_ecosystem_rules() {
    for input in ["cargo//foo", "cargo:/foo", "npm//scope/pkg", "pypi:/foo"] {
        assert!(
            matches!(PackageId::parse(input), Err(PackageIdParseError::LeadingSlash { .. })),
            "expected LeadingSlash for {input:?}"
        );
    }

    for input in [
        "cargo/foo",
        "cargo/",
        "cargo/-evil",
        "cargo/foo:bar",
        "npm:pkg",
        "pypi/a..b",
    ] {
        assert!(
            matches!(
                PackageId::bare(input),
                Err(PackageIdParseError::UnexpectedEcosystemPrefix { .. })
            ),
            "expected UnexpectedEcosystemPrefix for bare({input:?})"
        );
    }

    let pypi_dots = PackageId::prefixed(Ecosystem::Pypi, "My..Lib").unwrap();
    assert!(matches!(
        pypi_dots.with_ecosystem(Ecosystem::Cargo),
        Err(PackageIdParseError::PathTraversal { .. })
    ));
    assert!(matches!(
        pypi_dots.with_ecosystem(Ecosystem::Npm),
        Err(PackageIdParseError::PathTraversal { .. })
    ));
    assert_eq!(pypi_dots.with_ecosystem(Ecosystem::Pypi).unwrap(), pypi_dots);

    let nested = PackageId::parse("cargo/npm/foo").unwrap();
    assert!(matches!(
        nested.as_bare(),
        Err(PackageIdParseError::UnexpectedEcosystemPrefix { .. })
    ));
    assert_eq!(
        PackageId::prefixed(Ecosystem::Cargo, "foo").unwrap().as_bare().unwrap(),
        PackageId::bare("foo").unwrap()
    );
}

use proptest::prelude::*;
proptest! {
    #[test]
    fn proptest_package_id_parse_never_panics(s in "\\PC*") {
        let _res = PackageId::parse(&s);
    }
}
