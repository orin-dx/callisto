use super::*;
use clap::CommandFactory;

/// `Command::name()` is hand-maintained (a `match` per variant), so it can
/// drift from what clap actually parses each subcommand as; this checks
/// every one of its outputs against clap's own registered subcommand
/// names.
#[test]
fn command_name_matches_every_clap_subcommand_name() {
    let mut cmd = Cli::command();
    cmd.build();
    let clap_names: std::collections::BTreeSet<&str> = cmd.get_subcommands().map(|s| s.get_name()).collect();

    let variants = [
        Command::Add(AddArgs {
            packages: vec![],
            summary: None,
        }),
        Command::Status(StatusArgs {
            strict: false,
            check: false,
            since: None,
        }),
        Command::Matrix(MatrixArgs::default()),
        Command::Version(VersionArgs {
            no_refresh_lockfiles: false,
            strict: false,
            allow_empty_changesets: false,
            diff: false,
            emit_decision: None,
            emit_preview: None,
        }),
        Command::Pre(PreArgs::Exit),
        Command::Snapshot(SnapshotArgs {
            tag: String::new(),
            strict: false,
        }),
        Command::Init(InitArgs::default()),
        Command::ComposePrBody(ComposePrBodyArgs {
            existing_body: None,
            branch: None,
            preview: None,
            publish_plan: false,
        }),
        Command::Release(ReleaseCommandArgs {
            command: None,
            packages: vec![],
            receipt: None,
        }),
        Command::ReleasePr(ReleasePrArgs::CommitPlan(ReleasePrCommitPlanArgs {
            base_commit: String::new(),
            message: String::new(),
            out: None,
        })),
        Command::Completions(CompletionsArgs {
            shell: clap_complete::Shell::Bash,
        }),
        Command::Schema(SchemaArgs::default()),
        Command::Help(HelpArgs::default()),
    ];
    for variant in &variants {
        assert!(
            clap_names.contains(variant.name()),
            "Command::name() returned {:?}, which clap does not register as a subcommand name; got: {clap_names:?}",
            variant.name()
        );
    }
}

#[test]
fn init_artifact_targets_drop_the_space_after_a_comma() {
    use clap::Parser;

    let cli = Cli::try_parse_from(["callisto", "init", "--artifact-target", "a-b, c-d"]).unwrap();
    let Command::Init(args) = cli.command else {
        panic!("not init")
    };
    assert_eq!(args.artifact_targets, ["a-b", "c-d"]);
}

#[test]
fn release_plan_requires_exactly_one_authority_mode() {
    use clap::Parser;

    assert!(Cli::try_parse_from(["callisto", "release", "plan", "--out", "intent.json"]).is_err());
    assert!(Cli::try_parse_from([
        "callisto",
        "release",
        "plan",
        "--package",
        "cargo/demo",
        "--from-release-commit",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "--out",
        "intent.json",
    ])
    .is_err());
    assert!(Cli::try_parse_from([
        "callisto",
        "release",
        "plan",
        "--from-release-commit",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "--out",
        "intent.json",
    ])
    .is_err());
    assert!(Cli::try_parse_from([
        "callisto",
        "release",
        "plan",
        "--from-release-commit",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "--decision",
        "release-decision.json",
        "--out",
        "intent.json",
    ])
    .is_ok());
}

#[test]
fn release_artifact_manifest_requires_all_explicit_paths() {
    use clap::Parser;

    assert!(Cli::try_parse_from(["callisto", "release", "artifact-manifest"]).is_err());
    assert!(Cli::try_parse_from([
        "callisto",
        "release",
        "artifact-manifest",
        "--intent",
        "intent.json",
        "--artifact-dir",
        "artifacts",
        "--out",
        "manifest.json",
    ])
    .is_ok());
}

/// The removed publish commands are rejected as unknown.
#[test]
fn legacy_publish_commands_are_unrecognized() {
    use clap::Parser;

    for args in [
        vec!["callisto", "publish"],
        vec!["callisto", "plan-publish"],
        vec!["callisto", "tag", "--plan", "plan.json"],
        vec!["callisto", "filter-plan", "--plan", "p.json", "--report", "r.json"],
    ] {
        let error = Cli::try_parse_from(&args)
            .err()
            .unwrap_or_else(|| panic!("{args:?} parsed"));
        assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand, "{args:?}");
    }
}

/// Bare release takes repeatable `--package`, not `--from-release-commit`.
#[test]
fn bare_release_accepts_packages_and_rejects_release_commit() {
    use clap::Parser;

    let cli = Cli::try_parse_from([
        "callisto",
        "release",
        "--dry-run",
        "--package",
        "cargo/a",
        "--package",
        "npm/b",
        "--receipt",
        "/tmp/receipt.json",
    ])
    .unwrap();
    assert!(cli.global.dry_run);
    let Command::Release(args) = cli.command else {
        panic!("expected release");
    };
    assert!(args.command.is_none());
    assert_eq!(args.packages, ["cargo/a", "npm/b"]);
    assert_eq!(args.receipt, Some(PathBuf::from("/tmp/receipt.json")));

    let bare = Cli::try_parse_from(["callisto", "release"]).unwrap();
    assert!(matches!(
        bare.command,
        Command::Release(ReleaseCommandArgs { command: None, .. })
    ));

    assert!(Cli::try_parse_from(["callisto", "release", "--from-release-commit", &"a".repeat(40)]).is_err());
    assert!(Cli::try_parse_from(["callisto", "release", "--package", "cargo/a", "inspect", "--input", "x"]).is_err());
}

/// clap's automatic `help` subcommand is disabled (it would otherwise
/// widen the eight-command `--help` listing's implicit surface), but a
/// hidden `help` subcommand of our own parses in its place, and
/// `-h`/`--help` still work on the root command and on subcommands.
#[test]
fn help_subcommand_parses_and_flag_help_still_works() {
    use clap::Parser;

    let help_sub = Cli::try_parse_from(["callisto", "help"]).expect("`callisto help` must parse");
    assert!(matches!(help_sub.command, Command::Help(HelpArgs { command }) if command.is_empty()));

    let help_sub_command =
        Cli::try_parse_from(["callisto", "help", "status"]).expect("`callisto help status` must parse");
    assert!(matches!(help_sub_command.command, Command::Help(HelpArgs { command }) if command == ["status"]));

    let root_flag = Cli::try_parse_from(["callisto", "--help"]);
    assert_eq!(
        root_flag.err().unwrap().kind(),
        clap::error::ErrorKind::DisplayHelp,
        "-h/--help must still work on the root command"
    );

    let sub_flag = Cli::try_parse_from(["callisto", "status", "--help"]);
    assert_eq!(
        sub_flag.err().unwrap().kind(),
        clap::error::ErrorKind::DisplayHelp,
        "-h/--help must still work on subcommands"
    );
}

/// Plumbing subcommands stay callable but hidden
/// from `callisto --help` and `callisto release --help`.
#[test]
fn plumbing_subcommands_are_hidden_but_callable() {
    let mut cmd = Cli::command();
    cmd.build();

    for name in ["matrix", "schema", "compose-pr-body", "release-pr", "help"] {
        let sub = cmd
            .get_subcommands()
            .find(|s| s.get_name() == name)
            .unwrap_or_else(|| panic!("{name} must still be a registered subcommand"));
        assert!(sub.is_hide_set(), "{name} must be hidden from top-level --help");
    }

    let release = cmd
        .get_subcommands()
        .find(|s| s.get_name() == "release")
        .expect("release subcommand must exist");
    for name in [
        "plan",
        "inspect",
        "build-python",
        "pack-npm",
        "package-cargo",
        "artifact-manifest",
        "execute",
    ] {
        let sub = release
            .get_subcommands()
            .find(|s| s.get_name() == name)
            .unwrap_or_else(|| panic!("release {name} must still be a registered subcommand"));
        assert!(sub.is_hide_set(), "release {name} must be hidden from `release --help`");
    }

    // Still callable: parsing succeeds for every hidden subcommand.
    use clap::Parser;
    assert!(Cli::try_parse_from(["callisto", "matrix"]).is_ok());
    assert!(Cli::try_parse_from(["callisto", "schema"]).is_ok());
    assert!(Cli::try_parse_from(["callisto", "compose-pr-body"]).is_ok());
    assert!(Cli::try_parse_from(["callisto", "help"]).is_ok());
    // The one hidden `help` is at the root: no command has its own, and completions must not offer one.
    assert!(Cli::try_parse_from(["callisto", "help", "release", "plan"]).is_ok());
    assert!(Cli::try_parse_from(["callisto", "pre", "help"]).is_err());
    assert!(Cli::try_parse_from(["callisto", "release", "help"]).is_err());
    assert!(Cli::try_parse_from([
        "callisto",
        "release",
        "plan",
        "--package",
        "cargo/demo",
        "--out",
        "intent.json"
    ])
    .is_ok());
    assert!(Cli::try_parse_from(["callisto", "release", "inspect", "--input", "x"]).is_ok());
    assert!(Cli::try_parse_from([
        "callisto",
        "release-pr",
        "decide",
        "--snapshot",
        "-",
        "--repository",
        "o/r",
        "--base-branch",
        "main",
        "--release-branch",
        "release"
    ])
    .is_ok());
}

/// `validate` is removed, not merely hidden --
/// parsing it must fail as an unrecognized subcommand.
#[test]
fn validate_subcommand_fails_to_parse() {
    use clap::Parser;
    assert!(
        Cli::try_parse_from(["callisto", "validate"]).is_err(),
        "`validate` must no longer parse as a subcommand"
    );
}

/// A comma-separated `--artifact-target` value keeps every
/// entry, including empties, so `collect_answers` can error naming the empty one.
#[test]
fn artifact_target_flag_splits_on_comma() {
    use clap::Parser;
    let cli = Cli::parse_from(["callisto", "init", "--artifact-target", "a,,b"]);
    let Command::Init(args) = cli.command else {
        panic!("expected Init command");
    };
    assert_eq!(args.artifact_targets, vec!["a", "", "b"]);
}

/// `schema --type` is a `ValueEnum`: an unrecognized value is a clap usage
/// error (exit 2); there is no `CliError` variant for this case.
#[test]
fn schema_type_rejects_unknown_value_as_a_usage_error() {
    use clap::Parser;
    let err = match Cli::try_parse_from(["callisto", "schema", "--type", "validate"]) {
        Ok(_) => panic!("expected `--type validate` to be rejected"),
        Err(err) => err,
    };
    assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
}

/// The on-disk `.changeset/pre.json` file schema is named `pre-state`,
/// distinct from `callisto pre`'s own `--format json` report -- the
/// rename this replaces `--type pre` with, since it described the file,
/// not the command's report.
#[test]
fn schema_type_accepts_pre_state() {
    use clap::Parser;
    let cli = Cli::parse_from(["callisto", "schema", "--type", "pre-state"]);
    let Command::Schema(args) = cli.command else {
        panic!("expected Schema command");
    };
    assert_eq!(args.target_type, Some(SchemaReportType::PreState));
}

/// The error envelope names the same `command` as the success report: the subcommand where the report has one.
#[test]
fn report_name_includes_the_subcommand_where_its_report_does() {
    use clap::Parser;
    let name = |args: &[&str]| {
        Cli::try_parse_from(args)
            .unwrap_or_else(|error| panic!("{args:?}: {error}"))
            .command
            .report_name()
    };
    assert_eq!(name(&["callisto", "status"]), "status");
    assert_eq!(name(&["callisto", "release", "--dry-run"]), "release");
    assert_eq!(name(&["callisto", "release", "pending"]), "release pending");
    assert_eq!(
        name(&["callisto", "release", "plan", "--package", "cargo/a", "--out", "o.json"]),
        "release plan"
    );
    assert_eq!(
        name(&["callisto", "release-pr", "verify", "--decision", "d", "--snapshot", "s"]),
        "release-pr verify"
    );
    assert_eq!(
        name(&[
            "callisto",
            "release-pr",
            "commit-plan",
            "--base-commit",
            "b",
            "--message",
            "m"
        ]),
        "release-pr commit-plan"
    );
    // Every mapping the error envelope uses is the success report's own COMMAND, so the two cannot drift.
    use callisto_model::{
        ReleaseArtifactManifestReport, ReleaseExecuteReport, ReleasePlanReport, ReleasePrCommitPlanReport,
        ReleasePrDecideReport, ReleasePrVerifyReport, Report,
    };
    assert_eq!(
        name(&[
            "callisto",
            "release",
            "execute",
            "--intent",
            "i.json",
            "--receipt",
            "r.json",
            "--orchestration-revision",
            "0123456789abcdef0123456789abcdef01234567"
        ]),
        ReleaseExecuteReport::COMMAND
    );
    assert_eq!(
        name(&[
            "callisto",
            "release",
            "artifact-manifest",
            "--intent",
            "i.json",
            "--artifact-dir",
            "d",
            "--out",
            "o.json"
        ]),
        ReleaseArtifactManifestReport::COMMAND
    );
    assert_eq!(
        name(&["callisto", "release", "plan", "--package", "cargo/a", "--out", "o.json"]),
        ReleasePlanReport::COMMAND
    );
    assert_eq!(
        name(&[
            "callisto",
            "release-pr",
            "decide",
            "--snapshot",
            "s",
            "--repository",
            "o/r",
            "--base-branch",
            "main",
            "--release-branch",
            "r"
        ]),
        ReleasePrDecideReport::COMMAND
    );
    assert_eq!(
        name(&["callisto", "release-pr", "verify", "--decision", "d", "--snapshot", "s"]),
        ReleasePrVerifyReport::COMMAND
    );
    assert_eq!(
        name(&[
            "callisto",
            "release-pr",
            "commit-plan",
            "--base-commit",
            "b",
            "--message",
            "m"
        ]),
        ReleasePrCommitPlanReport::COMMAND
    );
}

#[test]
fn version_diff_parses_with_dry_run_before_or_after_subcommand() {
    use clap::Parser;

    let before = Cli::try_parse_from(["callisto", "--dry-run", "version", "--diff"]).unwrap();
    assert!(before.global.dry_run);
    assert!(matches!(
        before.command,
        Command::Version(VersionArgs { diff: true, .. })
    ));

    let after = Cli::try_parse_from(["callisto", "version", "--dry-run", "--diff"]).unwrap();
    assert!(after.global.dry_run);
    assert!(matches!(
        after.command,
        Command::Version(VersionArgs { diff: true, .. })
    ));
}
