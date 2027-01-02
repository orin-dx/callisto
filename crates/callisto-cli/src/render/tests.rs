use super::*;
use callisto_model::{
    BumpRecord, Ecosystem, PackageId, ReleaseTrigger, Severity, StatusPackageRecord, Version, VersionGrammar,
};

fn v1() -> Version {
    Version::parse("1.0.0", VersionGrammar::SemVer).unwrap()
}

fn pkg(name: &str) -> PackageId {
    PackageId::prefixed(Ecosystem::Cargo, name).unwrap()
}

fn status_pkg(name: &str, severity: Option<Severity>, changesets: Vec<&str>) -> StatusPackageRecord {
    StatusPackageRecord {
        package: pkg(name),
        current_version: v1(),
        last_tag: None,
        last_released_version: None,
        pending_severity: severity,
        changed_since_last_tag: false,
        release_trigger: ReleaseTrigger::Changeset,
        pending_changesets: changesets.into_iter().map(|s| s.to_string()).collect(),
    }
}

/// The rendered bytes as they read with color off.
fn plain(bytes: Vec<u8>) -> String {
    anstream::adapter::strip_str(&String::from_utf8(bytes).unwrap()).to_string()
}

// QW-2: render_status must not produce "Some(" in output.
#[test]
fn render_status_no_some_wrapper_in_output() {
    let report = StatusReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        has_changesets: true,
        pending: 1,
        packages: vec![status_pkg("crate-a", Some(Severity::Minor), vec!["cs-001"])],
        diagnostics: vec![],
    };
    let mut out = Vec::new();
    render_status(&report, &mut out).unwrap();
    let text = plain(out);
    assert!(
        !text.contains("Some("),
        "render_status output must not contain 'Some('; got: {text}"
    );
    assert!(
        text.contains("minor"),
        "render_status output should contain severity 'minor'; got: {text}"
    );
}

/// `render_diagnostics` prints each diagnostic's severity with its
/// `Display` impl (lowercase, e.g. `warning`), not `{:?}`'s PascalCase
/// Rust variant name.
#[test]
fn render_diagnostics_prints_lowercase_severity() {
    use callisto_model::{Diagnostic, DiagnosticCode, DiagnosticSeverity};

    let diagnostics = vec![Diagnostic {
        code: DiagnosticCode::EmptyChangeset,
        severity: DiagnosticSeverity::Warning,
        message: "no pending changesets".to_string(),
        package: None,
        path: None,
        error_under_strict: false,
        governed_by: None,
    }];
    let mut out = Vec::new();
    render_diagnostics(&diagnostics, None, &mut out).unwrap();
    let text = plain(out);
    assert!(text.contains("warning: "), "got: {text}");
    assert!(
        !text.contains("Warning"),
        "must not print Debug's PascalCase form; got: {text}"
    );
}

// QW-9: render_publish with empty plan should say "nothing to publish".
/// Text-format output for a report with at least one platform
/// target must be non-empty and must not
/// parse as JSON.
#[test]
fn render_matrix_produces_non_json_non_empty_output() {
    use callisto_model::{MatrixReport, PlatformTarget, PlatformTargetGroup, PlatformTargetKind};
    use std::collections::BTreeMap;

    let mut platform_targets = BTreeMap::new();
    platform_targets.insert(
        "native-mod".to_string(),
        PlatformTargetGroup {
            kind: PlatformTargetKind::Napi,
            targets: vec![PlatformTarget {
                triple: "aarch64-apple-darwin".to_string(),
                host_runner: "macos-15-intel".to_string(),
                use_cross: false,
                artifact_name: "native-mod-darwin-arm64".to_string(),
                package_dir: "native-mod".to_string(),
                package_name: "native-mod".to_string(),
                manifest_path: None,
            }],
        },
    );
    let report = MatrixReport {
        schema_version: 1,
        platform_targets,
        diagnostics: vec![],
    };

    let mut buf = Vec::new();
    render_matrix(&report, &mut buf).unwrap();
    let text = plain(buf);

    assert!(!text.is_empty(), "table output must not be empty");
    assert!(
        serde_json::from_str::<serde_json::Value>(&text).is_err(),
        "table output must not itself parse as JSON: {text}"
    );
    assert!(
        text.contains("native-mod"),
        "table must mention the package name: {text}"
    );
    assert!(
        text.contains("aarch64-apple-darwin"),
        "table must mention the triple: {text}"
    );
}

/// Render_matrix must surface a diagnostic's triple/message in
/// the human-readable table output, not just its presence.
#[test]
fn render_matrix_renders_diagnostics_for_unrecognised_triple() {
    use callisto_model::{Diagnostic, DiagnosticCode, DiagnosticSeverity, MatrixReport, PackageId};
    use std::collections::BTreeMap;

    let report = MatrixReport {
        schema_version: 1,
        platform_targets: BTreeMap::new(),
        diagnostics: vec![Diagnostic {
            code: DiagnosticCode::UnrecognisedPlatformTriple,
            severity: DiagnosticSeverity::Warning,
            message: "package `native-mod` declares unrecognised platform triple `sparc64-unknown-linux-gnu` in `napi.targets`".to_string(),
            package: Some(PackageId::bare("native-mod").unwrap()),
            path: None,
            error_under_strict: false,
            governed_by: None,
        }],
    };

    let mut buf = Vec::new();
    render_matrix(&report, &mut buf).unwrap();
    let text = plain(buf);

    assert!(
        text.contains("sparc64-unknown-linux-gnu"),
        "table output must mention the unrecognised triple: {text}"
    );
    assert!(
        text.contains("native-mod"),
        "table output must mention the offending package: {text}"
    );
}

#[test]
fn render_snapshot_lists_snapshot_tag_and_bumps() {
    let report = SnapshotReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        snapshot_tag: "0.0.0-canary-abc1234".to_string(),
        bumps: vec![BumpRecord {
            package: pkg("crate-a"),
            from: v1(),
            to: Version::parse("0.0.0-canary-abc1234", VersionGrammar::SemVer).unwrap(),
            severity: Severity::Patch,
            governed_by: None,
            reason: None,
        }],
        diagnostics: vec![],
    };
    let tmp = tempfile::tempdir().unwrap();
    let cfg = callisto_graph::config::load(tmp.path()).unwrap();
    let mut out = Vec::new();
    render_snapshot(&report, &cfg, &mut out).unwrap();
    let text = plain(out);
    assert!(text.contains("0.0.0-canary-abc1234"), "got: {text}");
    assert!(text.contains("crate-a"), "got: {text}");
}

#[test]
fn render_snapshot_surfaces_diagnostics_in_text_output() {
    use callisto_model::{Diagnostic, DiagnosticCode, DiagnosticSeverity};

    let tmp = tempfile::tempdir().unwrap();
    let cfg = callisto_graph::config::load(tmp.path()).unwrap();
    let report = SnapshotReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        snapshot_tag: "0.0.0-canary-abc1234".to_string(),
        bumps: vec![],
        diagnostics: vec![Diagnostic {
            code: DiagnosticCode::CatalogSpecNotRewritten,
            severity: DiagnosticSeverity::Warning,
            message: "spec `catalog:` for `lib` could not be tested for coverage".to_string(),
            package: Some(pkg("app")),
            path: Some(std::path::PathBuf::from("packages/app/package.json")),
            governed_by: None,
            error_under_strict: false,
        }],
    };
    let mut out = Vec::new();
    render_snapshot(&report, &cfg, &mut out).unwrap();
    let text = plain(out);
    assert!(
        text.contains("CatalogSpecNotRewritten") || text.contains("catalog:"),
        "expected snapshot diagnostic in text output, got: {text}"
    );
}

#[test]
fn render_init_reports_written_or_dry_run() {
    let report = |initialized| InitReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        initialized,
        config_path: std::path::PathBuf::from("callisto.toml"),
        config: String::new(),
        files: vec![std::path::PathBuf::from("callisto.toml")],
        diagnostics: vec![],
    };
    let render = |report| {
        let mut out = Vec::new();
        render_init(&report, &mut out).unwrap();
        plain(out)
    };
    assert_eq!(
        render(report(true)),
        "Initialized callisto configuration at callisto.toml\n"
    );
    assert!(render(report(false)).starts_with("[DRY-RUN]"));
}

// Every file beyond `config_path` (workflow, changeset README) is listed too, dry-run included.
#[test]
fn render_init_lists_every_file_including_under_dry_run() {
    let report = InitReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        initialized: false,
        config_path: std::path::PathBuf::from("callisto.toml"),
        config: String::new(),
        files: vec![
            std::path::PathBuf::from("callisto.toml"),
            std::path::PathBuf::from(".changeset/README.md"),
            std::path::PathBuf::from(".github/workflows/callisto-release.yml"),
        ],
        diagnostics: vec![],
    };
    let mut out = Vec::new();
    render_init(&report, &mut out).unwrap();
    let text = plain(out);
    assert!(text.contains(".changeset/README.md"), "got: {text}");
    assert!(text.contains(".github/workflows/callisto-release.yml"), "got: {text}");
}

/// `render_version` must call
/// `render::attribution` for every bump and diagnostic that carries a
/// `governed_by`, and must stay silent for the ones that don't.
#[test]
fn render_version_prints_attribution_for_governed_bump_and_diagnostic() {
    use callisto_model::{ConfigKey, Diagnostic, DiagnosticCode, DiagnosticSeverity};

    let tmp = tempfile::tempdir().unwrap();
    let cfg = callisto_graph::config::load(tmp.path()).unwrap();

    let report = VersionReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        bumps: vec![
            BumpRecord {
                package: pkg("crate-a"),
                from: v1(),
                to: v1(),
                severity: Severity::Patch,
                governed_by: Some(ConfigKey::CASCADE_BUMP_SEVERITY),
                reason: None,
            },
            BumpRecord {
                package: pkg("crate-b"),
                from: v1(),
                to: v1(),
                severity: Severity::Patch,
                governed_by: None,
                reason: None,
            },
        ],
        lockfile_refresh_results: None,
        diagnostics: vec![Diagnostic {
            code: DiagnosticCode::EmptyChangeset,
            severity: DiagnosticSeverity::Warning,
            message: "No pending changesets found in workspace".to_string(),
            package: None,
            path: None,
            error_under_strict: false,
            governed_by: Some(ConfigKey::VALIDATION_ALLOW_EMPTY_CHANGESETS),
        }],
    };

    let mut out = Vec::new();
    render_version(&report, &cfg, &mut out).unwrap();
    let text = plain(out);

    assert!(
        text.contains("crate-a") && text.contains("governed by [cascade].bump-severity = patch (default)"),
        "governed bump must be followed by its attribution line; got:\n{text}"
    );
    assert_eq!(
        text.matches("governed by [cascade]").count(),
        1,
        "the ungoverned crate-b bump must not print an attribution line; got:\n{text}"
    );
    assert!(
        text.contains("governed by [validation].allow-empty-changesets = false (default)"),
        "governed diagnostic must be followed by its attribution line; got:\n{text}"
    );
}

#[test]
fn render_status_aligns_columns_by_the_longest_name() {
    let report = StatusReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        has_changesets: true,
        pending: 1,
        packages: vec![
            status_pkg("a-much-longer-name", Some(Severity::Minor), vec!["cs-001"]),
            status_pkg("b", None, vec![]),
        ],
        diagnostics: vec![],
    };
    let mut out = Vec::new();
    render_status(&report, &mut out).unwrap();
    let text = plain(out);
    let lines: Vec<&str> = text.lines().take(3).collect();
    let column = |line: &str, word: &str| line.find(word).unwrap();
    assert_eq!(column(lines[1], "minor"), column(lines[0], "Pending"), "got:\n{text}");
    assert_eq!(column(lines[2], "none"), column(lines[0], "Pending"), "got:\n{text}");
}

/// No text-format renderer emits `schema v\d+` (that's `callisto schema`'s exemption alone).
#[test]
fn no_renderer_emits_schema_version_text() {
    let schema_v_regex = |text: &str| {
        text.match_indices("schema v")
            .any(|(i, m)| text[i + m.len()..].chars().next().is_some_and(|c| c.is_ascii_digit()))
    };

    let mut out = Vec::new();
    render_status(
        &StatusReport {
            schema_version: 7,
            has_changesets: false,
            pending: 0,
            packages: vec![],
            diagnostics: vec![],
        },
        &mut out,
    )
    .unwrap();
    assert!(!schema_v_regex(&plain(out)));

    let mut out = Vec::new();
    render_matrix(
        &callisto_model::MatrixReport {
            schema_version: 7,
            platform_targets: Default::default(),
            diagnostics: vec![],
        },
        &mut out,
    )
    .unwrap();
    assert!(!schema_v_regex(&plain(out)));

    let tmp = tempfile::tempdir().unwrap();
    let cfg = callisto_graph::config::load(tmp.path()).unwrap();
    let mut out = Vec::new();
    render_version(
        &VersionReport {
            schema_version: 7,
            bumps: vec![],
            lockfile_refresh_results: None,
            diagnostics: vec![],
        },
        &cfg,
        &mut out,
    )
    .unwrap();
    assert!(!schema_v_regex(&plain(out)));
}

#[test]
fn render_version_says_why_each_package_bumps() {
    let bump = |name: &str, reason| callisto_model::BumpRecord {
        package: pkg(name),
        from: v1(),
        to: v1(),
        severity: Severity::Patch,
        governed_by: None,
        reason: Some(reason),
    };
    let report = callisto_model::VersionReport {
        schema_version: callisto_model::SCHEMA_VERSION,
        bumps: vec![
            bump(
                "crate-a",
                callisto_model::BumpReason::Changeset {
                    changesets: vec!["one".into()],
                },
            ),
            bump("crate-b", callisto_model::BumpReason::PreRelease { tag: "rc".into() }),
        ],
        lockfile_refresh_results: None,
        diagnostics: vec![],
    };
    let tmp = tempfile::tempdir().unwrap();
    let cfg = callisto_graph::config::load(tmp.path()).unwrap();
    let mut out = Vec::new();
    render_version(&report, &cfg, &mut out).unwrap();
    let text = plain(out);
    let reasons: Vec<&str> = text
        .lines()
        .skip(2)
        .map(|line| line.rsplit("  ").next().unwrap())
        .collect();
    assert_eq!(reasons, ["1 changeset", "pre mode rc"], "got:\n{text}");
}

#[test]
fn render_status_names_the_next_command_only_while_work_is_pending() {
    let text = |pending| {
        let report = StatusReport {
            schema_version: callisto_model::SCHEMA_VERSION,
            has_changesets: pending > 0,
            pending,
            packages: vec![],
            diagnostics: vec![],
        };
        let mut out = Vec::new();
        render_status(&report, &mut out).unwrap();
        plain(out)
    };
    assert!(text(1).ends_with("\nNext: `callisto version --dry-run` previews the release.\n"));
    assert_eq!(text(0), text(0).replace("Next:", ""));
}
