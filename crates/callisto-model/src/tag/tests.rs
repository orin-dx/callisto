use super::*;

#[test]
fn parses_valid_tag_template() {
    let tmpl = TagTemplate::parse("v{version}").unwrap();
    assert_eq!(tmpl.prefix(), "v");

    let ver = Version::parse("1.2.3", VersionGrammar::SemVer).unwrap();
    assert_eq!(tmpl.render(&ver).as_str(), "v1.2.3");
    assert_eq!(tmpl.extract_version_str("v1.2.3"), Some("1.2.3"));
}

#[test]
fn renders_a_scoped_package_tag() {
    let tmpl = TagTemplate::parse("@scope/pkg@{version}").unwrap();
    let ver = Version::parse("2.4.0", VersionGrammar::SemVer).unwrap();
    assert_eq!(tmpl.render(&ver).as_str(), "@scope/pkg@2.4.0");
}

#[test]
fn rejects_no_anchor() {
    let err = TagTemplate::parse("{version}").unwrap_err();
    assert!(matches!(err, TagTemplateError::NoLiteralAnchor { .. }));
}

#[test]
fn rejects_template_rendering_a_leading_hyphen() {
    // "-f{version}" renders "-f1.0.0", which `git tag` would read as an option, so reject it at
    // template-parse time.
    let err = TagTemplate::parse("-f{version}").unwrap_err();
    assert!(
        matches!(err, TagTemplateError::InvalidGitRefName { .. }),
        "expected InvalidGitRefName, got {err:?}"
    );
}

#[test]
fn parse_rejects_unknown_placeholder() {
    let err = TagTemplate::parse("v{foo}").unwrap_err();
    assert!(
        matches!(err, TagTemplateError::UnknownPlaceholder { ref placeholder, .. } if placeholder == "foo"),
        "expected UnknownPlaceholder{{placeholder: \"foo\"}}, got {err:?}"
    );
}

#[test]
fn parse_rejects_multiple_version_placeholders() {
    let err = TagTemplate::parse("{version}-{version}").unwrap_err();
    assert!(
        matches!(err, TagTemplateError::MultipleVersionPlaceholders { count: 2, .. }),
        "expected MultipleVersionPlaceholders{{count: 2}}, got {err:?}"
    );
}

#[test]
fn parse_rejects_glob_metacharacter_in_literal_text() {
    let err = TagTemplate::parse("v*{version}").unwrap_err();
    assert!(
        matches!(err, TagTemplateError::GlobMetacharacterInLiteral { ch: '*', .. }),
        "expected GlobMetacharacterInLiteral{{ch: '*'}}, got {err:?}"
    );
}

#[test]
fn default_for_builds_a_name_at_prefix_template() {
    let id = PackageId::Bare("my-pkg".to_string());
    let tmpl = TagTemplate::default_for(&id);
    assert_eq!(tmpl.as_str(), "my-pkg@{version}");

    let ver = Version::parse("1.0.0", VersionGrammar::SemVer).unwrap();
    assert_eq!(tmpl.render(&ver).as_str(), "my-pkg@1.0.0");
}

#[test]
fn default_for_qualifies_a_promoted_package() {
    let bare = PackageId::Bare("foo".to_string());
    let promoted = PackageId::Prefixed {
        ecosystem: crate::Ecosystem::Cargo,
        name: "foo".to_string(),
    };
    assert_eq!(TagTemplate::default_for(&bare).as_str(), "foo@{version}");
    assert_eq!(TagTemplate::default_for(&promoted).as_str(), "cargo/foo@{version}");
}

#[test]
fn extract_version_str_returns_none_on_prefix_or_suffix_mismatch() {
    let tmpl = TagTemplate::parse("v{version}-release").unwrap();

    // Wrong prefix.
    assert_eq!(tmpl.extract_version_str("x1.2.3-release"), None);
    // Wrong suffix.
    assert_eq!(tmpl.extract_version_str("v1.2.3-beta"), None);
    // Matches both prefix and suffix, but with nothing left for the version
    // (the tag IS exactly "v" + "-release" concatenated with no gap).
    assert_eq!(tmpl.extract_version_str("v-release"), Some(""));
}

#[test]
fn is_valid_git_ref_name_rejects_dotdot_and_at_brace() {
    assert!(!is_valid_git_ref_name("v1..2"), "'..' must be rejected");
    assert!(!is_valid_git_ref_name("v1@{2"), "'@{{' must be rejected");
}

#[test]
fn is_valid_git_ref_name_rejects_lock_suffixed_and_leading_dot_components() {
    assert!(
        !is_valid_git_ref_name("refs/heads/v1.lock"),
        "a '.lock'-suffixed component must be rejected"
    );
    assert!(
        !is_valid_git_ref_name("refs/.hidden/v1"),
        "a leading-dot component must be rejected"
    );
}

#[test]
fn is_valid_git_ref_name_rejects_control_and_reserved_characters() {
    assert!(!is_valid_git_ref_name("v1\t2"), "a control character must be rejected");
    assert!(!is_valid_git_ref_name("v1 2"), "a space must be rejected");
    for ch in ['~', '^', ':', '?', '*', '[', '\\'] {
        let candidate = format!("v1{ch}2");
        assert!(
            !is_valid_git_ref_name(&candidate),
            "'{ch}' must be rejected, got accepted for {candidate:?}"
        );
    }
}

#[test]
fn tag_name_parse_accepts_a_normal_tag() {
    let tag = TagName::parse("v1.2.3").unwrap();
    assert_eq!(tag.as_str(), "v1.2.3");
    assert_eq!(tag.to_string(), "v1.2.3");
}

#[test]
fn tag_name_parse_rejects_leading_hyphen_and_control_characters() {
    // A leading `-` is legal in a ref name, but callers pass tag names as bare positionals to
    // `git`/`gh`, which read it as a flag.
    assert!(matches!(
        TagName::parse("-f1.0.0"),
        Err(TagNameError::InvalidGitRefName { .. })
    ));
    assert!(matches!(
        TagName::parse("v1\t2"),
        Err(TagNameError::InvalidGitRefName { .. })
    ));
    assert!(TagName::parse("v1.2.3").is_ok());
}

#[test]
fn tag_name_serializes_and_deserializes_through_parse() {
    let tag = TagName::parse("v1.2.3").unwrap();
    let json = serde_json::to_string(&tag).unwrap();
    assert_eq!(json, "\"v1.2.3\"");
    let round_tripped: TagName = serde_json::from_str(&json).unwrap();
    assert_eq!(round_tripped, tag);
    assert!(serde_json::from_str::<TagName>("\"-f1.0.0\"").is_err());
}

// No test targets `select_last_tag`'s grammar-mismatch Err branch: `Version::compare` errors only
// when grammars differ, and `select_last_tag` parses every candidate with one grammar, so it is
// unreachable through the public API.

#[test]
fn select_last_tag_equal_version_prefers_lexicographically_higher_tag_name() {
    // SemVer build metadata (`+...`) is ignored in precedence, so two distinct tag strings parse
    // to an equal Version, as with two CI builds of one release.
    let tmpl = TagTemplate::parse("v{version}").unwrap();

    // Lexicographically-lower name arrives first: tie-break must still
    // pick the higher one, proving this isn't just "first wins".
    let sel = select_last_tag(&tmpl, VersionGrammar::SemVer, ["v1.0.0+build1", "v1.0.0+build2"]).unwrap();
    assert_eq!(sel.chosen.unwrap().name.as_str(), "v1.0.0+build2");

    // Lexicographically-higher name arrives first: tie-break must still
    // pick it, proving this isn't just "last wins" either.
    let sel = select_last_tag(&tmpl, VersionGrammar::SemVer, ["v1.0.0+build2", "v1.0.0+build1"]).unwrap();
    assert_eq!(sel.chosen.unwrap().name.as_str(), "v1.0.0+build2");
}

#[test]
fn select_last_tag_lower_version_does_not_replace_chosen() {
    let tmpl = TagTemplate::parse("v{version}").unwrap();
    let candidates = ["v2.0.0", "v1.0.0"];
    let sel = select_last_tag(&tmpl, VersionGrammar::SemVer, candidates).unwrap();
    assert_eq!(
        sel.chosen.unwrap().name.as_str(),
        "v2.0.0",
        "a lower version arriving after a higher one must not replace the chosen tag"
    );
}

#[test]
fn select_last_tag_higher_version_replaces_chosen() {
    let tmpl = TagTemplate::parse("v{version}").unwrap();
    let candidates = ["v1.0.0", "v2.0.0"];
    let sel = select_last_tag(&tmpl, VersionGrammar::SemVer, candidates).unwrap();
    assert_eq!(sel.chosen.unwrap().name.as_str(), "v2.0.0");
}

#[test]
fn select_last_tag_non_version_placeholder_is_skipped_with_diagnostic() {
    let tmpl = TagTemplate::parse("v{version}").unwrap();
    let candidates = ["v1.0.0", "vnotaversion"];
    let sel = select_last_tag(&tmpl, VersionGrammar::SemVer, candidates).unwrap();

    assert_eq!(sel.chosen.unwrap().name.as_str(), "v1.0.0");
    assert_eq!(
        sel.skipped.len(),
        1,
        "the unparseable candidate must be recorded as skipped, not silently dropped"
    );
    assert_eq!(sel.skipped[0].code, DiagnosticCode::TagGlobNonVersionMatch);
    assert_eq!(sel.skipped[0].severity, DiagnosticSeverity::Warning);
}
