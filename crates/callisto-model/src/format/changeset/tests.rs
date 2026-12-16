use super::*;

fn cs(entries: Vec<(&str, Severity)>, summary: &str) -> Changeset {
    Changeset {
        entries: entries
            .into_iter()
            .map(|(name, severity)| Entry {
                name: name.to_string(),
                severity,
            })
            .collect(),
        summary: summary.to_string(),
    }
}

#[test]
fn parses_a_single_entry_changeset() {
    let source = "---\n\"@myorg/foo\": minor\n---\n\nBumps the widget API.\n";
    let changeset = parse_changeset(source).unwrap();
    assert_eq!(
        changeset,
        cs(vec![("@myorg/foo", Severity::Minor)], "Bumps the widget API.")
    );
}

// A leading byte-order mark and CRLF or lone-CR line endings parse the same.
#[test]
fn a_byte_order_mark_and_every_line_ending_style_parse_the_same() {
    let expected = cs(vec![("cargo/foo", Severity::Minor)], "Bumps the widget API.");
    for source in [
        "---\ncargo/foo: minor\n---\n\nBumps the widget API.\n",
        "\u{feff}---\ncargo/foo: minor\n---\n\nBumps the widget API.\n",
        "---\r\ncargo/foo: minor\r\n---\r\n\r\nBumps the widget API.\r\n",
        "---\rcargo/foo: minor\r---\r\rBumps the widget API.\r",
        "\u{feff}---\r\ncargo/foo: minor\r\n---\r\n\r\nBumps the widget API.\r\n",
    ] {
        assert_eq!(parse_changeset(source).unwrap(), expected, "source: {source:?}");
    }
}

#[test]
fn parses_multiple_entries_mixed_quoted_and_bare() {
    let source = "---\ncargo/foo: patch\n\"@myorg/bar\": major\n---\n\nSummary text.\n";
    let changeset = parse_changeset(source).unwrap();
    assert_eq!(
        changeset,
        cs(
            vec![("cargo/foo", Severity::Patch), ("@myorg/bar", Severity::Major)],
            "Summary text."
        )
    );
}

#[test]
fn skips_comment_and_blank_lines_in_frontmatter() {
    let source = "---\n# a comment\n\ncargo/foo: patch\n---\n\nSummary.\n";
    let changeset = parse_changeset(source).unwrap();
    assert_eq!(changeset, cs(vec![("cargo/foo", Severity::Patch)], "Summary."));
}

#[test]
fn empty_frontmatter_with_nonempty_summary_is_valid() {
    let source = "---\n---\n\nDocs-only change, no version bump.\n";
    let changeset = parse_changeset(source).unwrap();
    assert_eq!(changeset, cs(vec![], "Docs-only change, no version bump."));
}

/// `@changesets/cli add --empty` writes exactly this shape; callisto must accept it, not
/// just the packages it happens to already know about.
#[test]
fn empty_frontmatter_and_empty_summary_is_valid() {
    let source = "---\n---\n\n";
    let changeset = parse_changeset(source).unwrap();
    assert_eq!(changeset, cs(vec![], ""));
}

#[test]
fn missing_opening_delimiter_is_an_error() {
    let err = parse_changeset("cargo/foo: patch\n\nSummary.\n").unwrap_err();
    assert_eq!(err, ParseError::MissingFrontmatterStart);
}

#[test]
fn unclosed_frontmatter_is_an_error() {
    let err = parse_changeset("---\ncargo/foo: patch\n\nSummary.\n").unwrap_err();
    assert_eq!(err, ParseError::UnclosedFrontmatter);
}

#[test]
fn crlf_input_parses_the_same_as_its_lf_twin() {
    let lf = "---\ncargo/foo: patch\n---\n\nSummary.\n";
    let crlf = "---\r\ncargo/foo: patch\r\n---\r\n\r\nSummary.\r\n";
    assert_eq!(parse_changeset(lf).unwrap(), parse_changeset(crlf).unwrap());
}

#[test]
fn round_trip_write_then_parse_reproduces_the_changeset() {
    let original = cs(
        vec![("cargo/foo", Severity::Patch), ("@myorg/bar", Severity::Major)],
        "Summary text.",
    );
    let written = write_changeset(&original).unwrap();
    let reparsed = parse_changeset(&written).unwrap();
    assert_eq!(reparsed, original);
}

#[test]
fn write_quotes_names_only_when_necessary() {
    let changeset = cs(
        vec![("cargo/foo", Severity::Patch), ("@myorg/bar", Severity::Major)],
        "Summary.",
    );
    let written = write_changeset(&changeset).unwrap();
    assert!(written.contains("cargo/foo: patch"));
    assert!(written.contains("\"@myorg/bar\": major"));
}

#[test]
fn write_always_uses_lf_and_ends_with_trailing_newline() {
    let changeset = cs(vec![("cargo/foo", Severity::Patch)], "Summary.");
    let written = write_changeset(&changeset).unwrap();
    assert!(!written.contains('\r'));
    assert!(written.ends_with('\n'));
    assert!(!written.ends_with("\n\n"));
}

/// Writing an empty changeset (no entries, no summary) must succeed, byte-for-byte matching
/// what `@changesets/cli add --empty` writes -- the two must round-trip through each other.
#[test]
fn write_accepts_empty_changeset() {
    let changeset = cs(vec![], "");
    let written = write_changeset(&changeset).unwrap();
    assert_eq!(written, "---\n---\n\n");
    assert_eq!(parse_changeset(&written).unwrap(), changeset);
}

/// A name the line grammar cannot hold is refused, never written in a form that reads back as another name.
#[test]
fn write_refuses_a_name_with_a_quote_carriage_return_or_line_feed() {
    for name in ["weird\"name", "bad\nname", "bad\rname", "bad\r\nname", "trailing\n"] {
        let changeset = cs(vec![("ok", Severity::Minor), (name, Severity::Patch)], "Summary.");
        assert_eq!(
            write_changeset(&changeset).unwrap_err(),
            WriteError::NameNotRepresentable {
                index: 1,
                name: name.to_string()
            },
            "{name:?}"
        );
    }
}

/// The reader rejects a name given twice, so the writer refuses to write one.
#[test]
fn write_refuses_a_name_given_twice() {
    let changeset = cs(vec![("a", Severity::Patch), ("a", Severity::Major)], "Summary.");
    assert_eq!(
        write_changeset(&changeset).unwrap_err(),
        WriteError::NameNotRepresentable {
            index: 1,
            name: "a".to_string()
        }
    );
}

/// The first repeat is refused wherever it falls, and a name refused earlier wins over a later repeat.
#[test]
fn write_refuses_the_first_repeat_in_entry_order() {
    for (names, index, name) in [
        (&["a", "a", "b", "c"][..], 1, "a"),
        (&["a", "b", "c", "b", "a"][..], 3, "b"),
        (&["a", "b", "c", "c"][..], 3, "c"),
        (&["a", "bad\nname", "a"][..], 1, "bad\nname"),
        (&["a", "b", "a", "bad\nname"][..], 2, "a"),
    ] {
        let changeset = cs(names.iter().map(|name| (*name, Severity::Patch)).collect(), "Summary.");
        assert_eq!(
            write_changeset(&changeset).unwrap_err(),
            WriteError::NameNotRepresentable {
                index,
                name: name.to_string()
            },
            "{names:?}"
        );
    }
}

/// Many distinct names, quoted and bare, are written in entry order and read back unchanged.
#[test]
fn many_distinct_names_are_written_in_order_and_read_back_unchanged() {
    let names: Vec<String> = (0..20_000)
        .map(|n| {
            if n % 2 == 0 {
                format!("pkg-{n:05}")
            } else {
                format!("pkg {n:05} ")
            }
        })
        .collect();
    let changeset = Changeset {
        entries: names
            .iter()
            .rev()
            .map(|name| Entry {
                name: name.clone(),
                severity: Severity::Minor,
            })
            .collect(),
        summary: "Summary.".to_string(),
    };
    let written = write_changeset(&changeset).unwrap();
    assert!(
        written.starts_with("---\n\"pkg 19999 \": minor\npkg-19998: minor\n"),
        "{}",
        &written[..80]
    );
    assert_eq!(parse_changeset(&written).unwrap(), changeset);
}

/// Every whitespace character the reader trims from a bare name is kept by quoting it, as are delimiters.
#[test]
fn names_with_boundary_whitespace_or_delimiters_read_back_unchanged() {
    for name in [
        " lead",
        "trail ",
        "\tlead",
        "trail\t",
        "\u{a0}lead",
        "trail\u{a0}",
        "\u{3000}wide",
        "line\u{2028}",
        "\u{85}next",
        "\u{b}vt",
        "in\tside",
        "in\u{a0}side",
        "a:b",
        "maven/org.example:core",
        "a#b",
        "#lead",
        "@scope/pkg",
        "cargo/foo",
        "plain",
        "-dash",
        "---",
        "42",
        "true",
        "null",
        "1.5",
        "0x1F",
    ] {
        let changeset = cs(vec![(name, Severity::Minor)], "Summary.");
        let written = write_changeset(&changeset).unwrap();
        assert_eq!(
            parse_changeset(&written).unwrap(),
            changeset,
            "{name:?} wrote {written:?}"
        );
    }
}

/// The written file uses LF only, so a summary's CR or CRLF line ends read back as the LF the reader yields.
#[test]
fn a_summary_with_carriage_returns_is_written_with_lf_line_ends() {
    let written = write_changeset(&cs(vec![("a", Severity::Patch)], "First\r\nSecond\rThird")).unwrap();
    assert!(!written.contains('\r'), "{written:?}");
    assert_eq!(parse_changeset(&written).unwrap().summary, "First\nSecond\nThird");
}

/// write_changeset must reject a changeset that has entries but an empty summary.
#[test]
fn write_rejects_empty_summary_with_entries() {
    let changeset = cs(vec![("cargo/foo", Severity::Patch)], "");
    let err = write_changeset(&changeset).unwrap_err();
    assert_eq!(err, WriteError::EmptySummary);
}

/// write_changeset must reject a whitespace-only summary even when entries are present.
#[test]
fn write_rejects_whitespace_only_summary_with_entries() {
    let changeset = cs(vec![("cargo/foo", Severity::Patch)], "   \n\t  ");
    let err = write_changeset(&changeset).unwrap_err();
    assert_eq!(err, WriteError::EmptySummary);
}

/// Each source reads as `@changesets/parse` 1.1.0 (`@changesets/cli` 3.1.0) reads it: frontmatter is YAML.
#[test]
fn frontmatter_parses_as_yaml() {
    let expected = cs(vec![("y", Severity::Patch), ("@scope/x", Severity::Minor)], "Summary.");
    for source in [
        "---\ny: patch\n'@scope/x': minor\n---\n\nSummary.\n",
        "---\ny: patch # why\n\"@scope/x\": minor\n---\n\nSummary.\n",
        "---\ny: \"patch\"\n\"@scope/x\": 'minor'\n---\n\nSummary.\n",
        "---\n{ y: patch, \"@scope/x\": minor }\n---\n\nSummary.\n",
        "\n\n---\ny: patch\n\"@scope/x\": minor\n  ---  \nSummary.\n",
    ] {
        assert_eq!(parse_changeset(source).unwrap(), expected, "source: {source:?}");
    }
    let colon = parse_changeset("---\nmaven/org.example:core: major\n---\n\nSummary.\n").unwrap();
    assert_eq!(colon, cs(vec![("maven/org.example:core", Severity::Major)], "Summary."));
    let scalars = parse_changeset("---\n42: patch\ntrue: minor\n---\n\nSummary.\n").unwrap();
    assert_eq!(
        scalars,
        cs(vec![("42", Severity::Patch), ("true", Severity::Minor)], "Summary.")
    );
    let no_summary = parse_changeset("---\ny: patch\n---\n").unwrap();
    assert_eq!(no_summary, cs(vec![("y", Severity::Patch)], ""));
}

/// Each source is one `@changesets/parse` 1.1.0 rejects.
#[test]
fn frontmatter_changesets_rejects_is_an_error() {
    let parse = |frontmatter: &str| parse_changeset(&format!("---\n{frontmatter}\n---\n\nSummary.\n")).unwrap_err();
    assert!(matches!(
        parse("@scope/x: minor"),
        ParseError::InvalidYaml { line: 2, .. }
    ));
    assert!(matches!(
        parse("a: patch\na: minor"),
        ParseError::InvalidYaml { line: 3, .. }
    ));
    assert!(matches!(parse("no colon here"), ParseError::InvalidYaml { .. }));
    assert!(matches!(parse("- a"), ParseError::InvalidYaml { .. }));
    assert!(matches!(parse("\"\": patch"), ParseError::InvalidName { .. }));
    assert!(matches!(parse("null: patch"), ParseError::InvalidName { .. }));
    assert!(matches!(
        parse("1: patch\n\"1\": minor"),
        ParseError::InvalidYaml { .. }
    ));
    for severity in ["Patch", "MAJOR", "critical", "", "1"] {
        assert!(
            matches!(parse(&format!("y: {severity}")), ParseError::InvalidSeverity { .. }),
            "{severity:?}"
        );
    }
}

use proptest::prelude::*;

/// Names drawn from letters plus whitespace, delimiter, quote and line-break characters.
fn any_name() -> impl Strategy<Value = String> {
    let special = prop::sample::select(vec![
        ' ', '\t', '\u{a0}', '\u{3000}', '\u{2028}', '\u{85}', '\u{b}', '\u{c}', ':', '#', '@', '/', '-', '"', '\'',
        '\r', '\n',
    ]);
    proptest::collection::vec(prop_oneof![3 => proptest::char::range('a', 'c'), 1 => special], 1..6)
        .prop_map(|chars| chars.into_iter().collect())
}

fn any_severity() -> impl Strategy<Value = Severity> {
    prop::sample::select(vec![Severity::None, Severity::Patch, Severity::Minor, Severity::Major])
}

proptest! {
    /// A changeset is either written so it reads back unchanged, or refused at the first name it cannot represent.
    #[test]
    fn written_changesets_read_back_unchanged(
        entries in proptest::collection::vec((any_name(), any_severity()), 1..4),
        summary in "[a-z][a-zA-Z0-9_ .,!\n]{0,40}",
    ) {
        let changeset = Changeset {
            entries: entries.into_iter().map(|(name, severity)| Entry { name, severity }).collect(),
            summary: summary.trim().to_string(),
        };
        let refused_at = changeset.entries.iter().enumerate().position(|(index, entry)| {
            entry.name.contains(['"', '\r', '\n']) || changeset.entries[..index].iter().any(|e| e.name == entry.name)
        });
        match (write_changeset(&changeset), refused_at) {
            (Ok(written), None) => prop_assert_eq!(parse_changeset(&written).unwrap(), changeset),
            (Err(WriteError::NameNotRepresentable { index, .. }), Some(expected)) => prop_assert_eq!(index, expected),
            (result, expected) => prop_assert!(false, "{:?} for {:?}, expected refusal at {:?}", result, changeset, expected),
        }
    }
}

/// Changesets 3.1 reserves `_` for metadata; it is not a package and does not change the bumps. Each source reads as
/// `probe` patch and `other` minor in `@changesets/parse` 1.1.0 (`@changesets/cli` 3.1.0).
#[test]
fn the_reserved_metadata_is_not_a_bump() {
    let expected = parse_changeset("---\n\"probe\": patch\nother: minor\n---\n\nA patch.\n").unwrap();
    for source in [
        "---\n\"probe\": patch\n_:\n  your: \"metadata here\"\n  number: 123\nother: minor\n---\n\nA patch.\n",
        "---\n_:\n  nested:\n    list:\n      - a\n      - b: patch\n\n# comment\n  after: comment\n\"probe\": patch\nother: minor\n---\n\nA patch.\n",
        "---\n\"probe\": patch\n\"_\": { a: 1, b: patch }\nother: minor\n---\n\nA patch.\n",
        "---\n\"probe\": patch\n_: {\n  a: 1 }\nother: minor\n---\n\nA patch.\n",
        "---\n\"probe\": patch\n_: {}\nother: minor\n---\n\nA patch.\n",
        "---\n  probe: patch\n  _:\n    a: 1\n  other: minor\n---\n\nA patch.\n",
        "---\n  probe: patch\n  _: {}\n  other: minor\n---\n\nA patch.\n",
        "---\nprobe: patch\n_: [1, 2]\nother: minor\n---\n\nA patch.\n",
        "---\nprobe: patch\n_:\n  - a\nother: minor\n---\n\nA patch.\n",
        "---\nprobe: patch\n_:\n- a\n# comment\n\n- b: major\nother: minor\n---\n\nA patch.\n",
        "---\n  probe: patch\n  _:\n  -\n  other: minor\n---\n\nA patch.\n",
        "---\nprobe: patch\n_: &x\n  a: 1\nother: minor\n---\n\nA patch.\n",
        "---\nprobe: patch\n_: !!map\n  a: 1\nother: minor\n---\n\nA patch.\n",
    ] {
        assert_eq!(parse_changeset(source).unwrap(), expected, "source: {source:?}");
    }
}

/// `_` holding a scalar, nothing or invalid YAML is an error, as `@changesets/parse` 1.1.0 rejects each source, so no
/// package can be named `_`.
#[test]
fn a_reserved_key_without_a_collection_is_an_error() {
    for source in [
        "---\n_: patch\n---\n\nA patch.\n",
        "---\nprobe: patch\n\"_\": minor\n---\n\nA patch.\n",
        "---\nprobe: patch\n_:\n---\n\nA patch.\n",
        "---\n_:\n  # no entries\nprobe: patch\n---\n\nA patch.\n",
    ] {
        assert_eq!(
            parse_changeset(source),
            Err(ParseError::InvalidMetadata),
            "source: {source:?}"
        );
    }
    for source in [
        "---\n_: {}\n  probe: patch\n---\n\nA patch.\n",
        "---\n_:\n\tchild: 1\nprobe: patch\n---\n\nA patch.\n",
    ] {
        assert!(
            matches!(parse_changeset(source), Err(ParseError::InvalidYaml { .. })),
            "source: {source:?}"
        );
    }
    assert!(matches!(
        parse_changeset("---\n_: {}\nprobe: patch\n_: {}\n---\n\nA patch.\n"),
        Err(ParseError::InvalidYaml { line: 4, .. })
    ));
    let changeset = cs(vec![("_", Severity::Patch)], "Summary.");
    assert_eq!(
        write_changeset(&changeset).unwrap_err(),
        WriteError::NameNotRepresentable {
            index: 0,
            name: "_".to_string()
        }
    );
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
