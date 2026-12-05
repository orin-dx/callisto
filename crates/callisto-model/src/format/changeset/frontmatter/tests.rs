use super::*;

#[test]
fn splits_bare_name_from_severity() {
    let (token, rest) = split_name_and_rest("cargo/foo: patch").unwrap();
    assert_eq!(token, NameToken::Bare("cargo/foo"));
    assert_eq!(rest, " patch");
}

#[test]
fn splits_quoted_name_from_severity() {
    let (token, rest) = split_name_and_rest("\"@myorg/foo\": minor").unwrap();
    assert_eq!(token, NameToken::Quoted("@myorg/foo".to_string()));
    assert_eq!(rest, " minor");
}

#[test]
fn quoted_name_containing_colon_is_not_mis_split() {
    // The reference `knope-dev/changesets` crate colon-splits before unquoting, which
    // mis-parses exactly this Maven-style identity.
    let (token, rest) = split_name_and_rest("\"maven/org.example:foo-core\": major").unwrap();
    assert_eq!(token, NameToken::Quoted("maven/org.example:foo-core".to_string()));
    assert_eq!(rest, " major");
}

#[test]
fn bare_name_uses_rsplit_once_on_colon() {
    // rsplit_once means only the LAST colon is the separator for a bare line.
    let (token, rest) = split_name_and_rest("weird:but:bare: patch").unwrap();
    assert_eq!(token, NameToken::Bare("weird:but:bare"));
    assert_eq!(rest, " patch");
}

#[test]
fn unclosed_quote_is_an_error() {
    let err = split_name_and_rest("\"@myorg/foo: minor").unwrap_err();
    assert_eq!(err, LineError::UnclosedQuotedName);
}

#[test]
fn content_between_closing_quote_and_colon_is_ambiguous() {
    let err = split_name_and_rest("\"@myorg/foo\" extra: minor").unwrap_err();
    assert_eq!(
        err,
        LineError::AmbiguousNameQuoting {
            raw: "\"@myorg/foo\" extra: minor".to_string()
        }
    );
}

#[test]
fn bare_line_with_no_colon_is_missing_separator() {
    let err = split_name_and_rest("no colon here").unwrap_err();
    assert_eq!(
        err,
        LineError::MissingSeparator {
            raw: "no colon here".to_string()
        }
    );
}

#[test]
fn parses_full_entry_line() {
    let entry = parse_entry_line("cargo/foo: patch").unwrap().unwrap();
    assert_eq!(entry.name, "cargo/foo");
    assert_eq!(entry.severity, Severity::Patch);
}

#[test]
fn parse_entry_line_rejects_empty_name() {
    let err = parse_entry_line("\"\": minor").unwrap_err();
    assert_eq!(err, LineError::EmptyName);
}

#[test]
fn parse_entry_line_rejects_invalid_severity() {
    let err = parse_entry_line("cargo/foo: critical").unwrap_err();
    assert!(matches!(err, LineError::InvalidSeverity { .. }));
}

#[test]
fn parse_entry_line_severity_is_case_insensitive() {
    let entry = parse_entry_line("cargo/foo: MAJOR").unwrap().unwrap();
    assert_eq!(entry.severity, Severity::Major);
}

#[test]
fn needs_quoting_flags_npm_scoped_names() {
    assert!(needs_quoting("@myorg/foo"));
}

#[test]
fn needs_quoting_allows_bare_cargo_style_names() {
    assert!(!needs_quoting("cargo/foo"));
}

#[test]
fn needs_quoting_flags_names_containing_colon() {
    assert!(needs_quoting("maven/org.example:foo-core"));
}

#[test]
fn needs_quoting_flags_empty_name() {
    assert!(needs_quoting(""));
}

#[test]
fn needs_quoting_flags_boundary_whitespace() {
    for name in ["foo ", " foo", "\tfoo", "foo\t", "\u{a0}foo", "foo\u{3000}"] {
        assert!(needs_quoting(name), "{name:?}");
    }
    assert!(!needs_quoting("in\tside"));
}
