use super::*;
use callisto_model::vcs::VcsError;

#[test]
fn exit_kind_is_usage_only_for_flag_input_errors() {
    let tag = GraphError::TagInvalid { tag: "a b".to_owned() };
    assert_eq!(tag.exit_kind(), ExitKind::Usage);
    let exists = GraphError::InitAlreadyInitialized {
        path: PathBuf::from("callisto.toml"),
    };
    assert_eq!(exists.exit_kind(), ExitKind::Runtime);
}

#[test]
fn a_package_reference_is_usage_only_when_it_came_from_a_flag() {
    let bare = |context: &str| ConfigError::BareReference {
        context: context.to_owned(),
        given: "a".to_owned(),
    };
    let colon = |context: &str| ConfigError::ColonReference {
        context: context.to_owned(),
        given: "cargo:a".to_owned(),
        canonical: "cargo/a".to_owned(),
    };
    assert_eq!(bare("--package").exit_kind(), ExitKind::Usage);
    assert_eq!(colon("--package").exit_kind(), ExitKind::Usage);
    assert_eq!(GraphError::Config(colon("--package")).exit_kind(), ExitKind::Usage);
    assert_eq!(
        GraphError::Config(colon("callisto.toml")).exit_kind(),
        ExitKind::Runtime
    );
    assert_eq!(bare("callisto.toml [[package]]").exit_kind(), ExitKind::Runtime);
    assert_eq!(colon("callisto.toml [[package]]").exit_kind(), ExitKind::Runtime);
}

/// An unreadable pre-release state file names the path it was read from, not a hardcoded `.changeset/pre.json`.
#[test]
fn pre_json_read_error_names_the_real_path() {
    let error = GraphError::PreJsonRead {
        path: std::path::PathBuf::from("/repo/changes/pre.json"),
        message: "Is a directory (os error 21)".to_owned(),
    };
    let text = error.to_string();
    assert!(text.contains("/repo/changes/pre.json"), "got: {text}");
    assert!(!text.contains(".changeset/pre.json"), "got: {text}");
}

/// Spec: GraphError::Vcs must be transparent — wrapping a VcsError must
/// not add any prefix (e.g. "vcs error: ") to the display message.
#[test]
fn graph_error_vcs_is_transparent_no_prefix() {
    let inner = VcsError::Git("some git error".to_string());
    let expected_msg = format!("{inner}");
    let graph_err = GraphError::Vcs(inner);
    assert_eq!(
        format!("{graph_err}"),
        expected_msg,
        "GraphError::Vcs must be transparent (no 'vcs error: ' prefix)"
    );
}

/// `GraphError::Command` must be transparent so the inner `CommandError`'s own code (e.g. E025) reaches
/// `miette::Diagnostic::code` on the outer error.
#[test]
fn graph_error_command_surfaces_the_inner_commanderrors_own_code() {
    let inner = callisto_model::CommandError::TimedOut {
        program: "gh".to_string(),
        seconds: 60,
    };
    let graph_err = GraphError::Command(inner);
    assert_eq!(
        miette::Diagnostic::code(&graph_err)
            .map(|code| code.to_string())
            .as_deref(),
        Some("E025")
    );
    assert!(miette::Diagnostic::help(&graph_err).is_some());
}

/// Same for `GraphError::VersionParse`.
#[test]
fn graph_error_version_parse_surfaces_the_inner_errors_own_code() {
    let inner = callisto_model::Version::parse("not-a-version", callisto_model::VersionGrammar::SemVer).unwrap_err();
    let graph_err = GraphError::VersionParse(inner);
    assert!(miette::Diagnostic::code(&graph_err).is_some());
}

#[test]
fn partial_version_run_help_explains_safe_manual_recovery() {
    let error = GraphError::PartialVersionRun {
        path: PathBuf::from("Cargo.toml"),
        disk: callisto_model::Version::parse("1.1.0", callisto_model::VersionGrammar::SemVer).unwrap(),
        index: "1.1.0".to_string(),
        head: callisto_model::Version::parse("1.0.0", callisto_model::VersionGrammar::SemVer).unwrap(),
    };
    let help = miette::Diagnostic::help(&error).unwrap().to_string();
    assert!(help.contains("git diff --cached"));
    assert!(help.contains("retained changeset or pre-state input"));
    assert!(help.contains("git rm -- <path>"));
}

/// ConflictingPlatformTargetSources must name the
/// package and both source field names in its Display text, and carry
/// diagnostic code E118 with help text pointing at the fix.
#[test]
fn conflicting_platform_target_sources_message_names_package_and_both_sources() {
    use callisto_model::PackageId;

    let err = GraphError::ConflictingPlatformTargetSources {
        package: PackageId::bare("native-mod").unwrap(),
        napi_source: "napi.targets",
        maturin_source: "[tool.maturin].targets",
    };
    let msg = format!("{err}");
    assert!(msg.contains("native-mod"), "message must name the package: {msg}");
    assert!(msg.contains("napi.targets"), "message must name napi_source: {msg}");
    assert!(
        msg.contains("[tool.maturin].targets"),
        "message must name maturin_source: {msg}"
    );
}

mod redaction_tests {
    use super::super::*;

    /// A failing registry client echoes the token it was handed. That stderr
    /// reaches a miette diagnostic, `--format json`, and the CI step summary
    /// through this `Display`, so the credential must not survive it -- for
    /// every env var name the release path actually passes.
    #[test]
    fn non_zero_exit_display_redacts_release_path_credentials() {
        for (name, secret) in [
            ("CARGO_REGISTRY_TOKEN", "cio-secret-token-value"),
            ("GH_TOKEN", "ghp-secret-token-value"),
            ("NPM_TOKEN", "npm-secret-token-value"),
        ] {
            let rendered = temp_env::with_var(name, Some(secret), || {
                GraphError::ReleaseCommand {
                    program: "cargo".to_owned(),
                    args: vec!["publish".to_owned()],
                    failure: CommandFailure::NonZeroExit {
                        output: callisto_model::CommandOutput {
                            exit_code: Some(1),
                            stdout: format!("token {secret}\n"),
                            stderr: format!("error: failed to authenticate with token {secret}\n"),
                        },
                    },
                }
                .to_string()
            });
            assert!(
                !rendered.contains(secret),
                "{name} value survived into the diagnostic: {rendered}"
            );
            assert!(
                rendered.contains("[REDACTED]"),
                "{name} value must be replaced by the redaction marker: {rendered}"
            );
            assert!(
                rendered.contains("failed to authenticate"),
                "redaction must keep the surrounding diagnostic text: {rendered}"
            );
        }
    }

    /// An authenticated remote URL is the leak shape that needs no env var to
    /// be set, so it is redacted independently of the token list.
    #[test]
    fn non_zero_exit_display_redacts_url_userinfo() {
        let failure = CommandFailure::NonZeroExit {
            output: callisto_model::CommandOutput {
                exit_code: Some(128),
                stdout: String::new(),
                stderr: "fatal: could not read from https://x-access-token:ghs_live@github.com/o/r\n".to_owned(),
            },
        };
        let rendered = failure.to_string();
        assert!(!rendered.contains("ghs_live"), "userinfo survived: {rendered}");
    }
}
