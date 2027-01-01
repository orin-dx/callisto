//! `status --check`'s well-formedness diagnostics, which cover what the removed `validate` reported.

mod common;

use std::fs;
use std::process::ExitCode;

use callisto_cli::cli::{AddArgs, GlobalArgs, OutputFormat, StatusArgs};
use callisto_cli::commands;

use common::setup_polyglot_git_repo;

/// A git repository where a Cargo crate and an npm package share the same
/// bare name (`foo`), so a changeset entry naming bare `foo` is ambiguous
/// between them.
fn setup_ambiguous_name_git_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    callisto_fixtures::git::init_repo(root);

    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/foo\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("crates/foo/src")).unwrap();
    fs::write(
        root.join("crates/foo/Cargo.toml"),
        "[package]\nname = \"foo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(root.join("crates/foo/src/lib.rs"), "pub fn hello() {}\n").unwrap();

    fs::create_dir_all(root.join("packages/foo")).unwrap();
    fs::write(
        root.join("packages/foo/package.json"),
        "{\n  \"name\": \"foo\",\n  \"version\": \"1.0.0\"\n}\n",
    )
    .unwrap();

    assert!(callisto_fixtures::git::git_command()
        .args(["add", "."])
        .current_dir(root)
        .status()
        .unwrap()
        .success());
    assert!(callisto_fixtures::git::git_command()
        .args(["commit", "-m", "Initial commit"])
        .current_dir(root)
        .status()
        .unwrap()
        .success());

    dir
}

fn global(root: &std::path::Path) -> GlobalArgs {
    GlobalArgs {
        format: OutputFormat::Json,
        cwd: root.to_path_buf(),
        dry_run: false,
    }
}

fn check_args() -> StatusArgs {
    StatusArgs {
        strict: false,
        check: true,
        since: None,
    }
}

#[test]
fn test_status_check_clean_workspace_exits_ok() {
    let dir = setup_polyglot_git_repo();
    let root = dir.path();
    let global = global(root);

    callisto_fixtures::scaffold_callisto(&global.cwd);

    assert_eq!(
        commands::add::handle(
            AddArgs {
                packages: vec!["cargo/core-crate:patch".to_string()],
                summary: Some("A valid changeset".to_string()),
            },
            &global,
        )
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );

    // A pending changeset with no diagnostic errors: exit code 0, not FAILURE
    // -- pending state never affects the exit code.
    let result = commands::status::handle(check_args(), &global);
    assert_eq!(
        result.unwrap(),
        ExitCode::SUCCESS,
        "status --check must succeed when all pending changesets are well-formed"
    );
}

#[test]
fn test_status_check_malformed_changeset_exits_failure() {
    let dir = setup_polyglot_git_repo();
    let root = dir.path();
    let global = global(root);

    callisto_fixtures::scaffold_callisto(&global.cwd);

    // A changeset naming an unknown package: an Error-severity `UnknownPackage` diagnostic.
    let changeset_dir = root.join(".changeset");
    fs::write(
        changeset_dir.join("bad-changeset.md"),
        "---\ncargo/does-not-exist: patch\n---\n\nSome change.\n",
    )
    .unwrap();

    let result = commands::status::handle(check_args(), &global);
    assert_eq!(
        result.unwrap(),
        ExitCode::FAILURE,
        "status --check must exit 1 (FAILURE) when a changeset names an unknown package"
    );
}

/// A changeset naming a bare package that's
/// ambiguous between ecosystems must report the `AmbiguousPackageName`
/// diagnostic (exit 1), not hard-error out of `status` entirely.
#[test]
fn test_status_check_ambiguous_bare_name_reports_diagnostic_not_hard_error() {
    let dir = setup_ambiguous_name_git_repo();
    let root = dir.path();
    let global = global(root);

    callisto_fixtures::scaffold_callisto(&global.cwd);
    // Same-named packages need distinct tag templates (E101).
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"npm/foo\"\ntag-template = \"npm-foo@{version}\"\n",
    )
    .unwrap();

    let changeset_dir = root.join(".changeset");
    fs::write(
        changeset_dir.join("ambiguous-changeset.md"),
        "---\nfoo: patch\n---\n\nSome change.\n",
    )
    .unwrap();

    let result = commands::status::handle(check_args(), &global);
    assert_eq!(
        result.unwrap(),
        ExitCode::FAILURE,
        "status --check must exit 1 (FAILURE) via the AmbiguousPackageName diagnostic, not hard-error"
    );
}

/// A fixed group whose package declares a napi target the group lacks: `version` warns about it.
fn setup_napi_target_drift_git_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    callisto_fixtures::scaffold_callisto(root);
    fs::create_dir_all(root.join("my-lib/src")).unwrap();
    fs::write(
        root.join("my-lib/Cargo.toml"),
        "[package]\nname = \"my-lib\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(root.join("my-lib/src/lib.rs"), "\n").unwrap();
    fs::write(
        root.join("my-lib/package.json"),
        "{\"name\":\"my-lib\",\"napi\":{\"targets\":[\"aarch64-apple-darwin\"]}}",
    )
    .unwrap();
    fs::write(
        root.join("callisto.toml"),
        "[[fixed-group]]\nname = \"solo\"\nmembers = [\"cargo/my-lib\"]\n",
    )
    .unwrap();
    fs::write(
        root.join(".changeset/bump.md"),
        "---\ncargo/my-lib: patch\n---\n\nFix it.\n",
    )
    .unwrap();
    callisto_fixtures::git::run_git(root, &["add", "."]);
    callisto_fixtures::git::run_git(root, &["commit", "-q", "-m", "initial workspace"]);
    dir
}

#[test]
fn test_status_check_strict_fails_on_a_napi_target_warning_that_check_alone_passes() {
    let dir = setup_napi_target_drift_git_repo();
    let global = global(dir.path());

    assert_eq!(
        commands::status::handle(check_args(), &global).unwrap(),
        ExitCode::SUCCESS
    );
    let strict = StatusArgs {
        strict: true,
        check: true,
        since: None,
    };
    assert_eq!(commands::status::handle(strict, &global).unwrap(), ExitCode::FAILURE);

    let runner = callisto_fixtures::git::GitRunner;
    let locator = callisto_graph::locate::IgnoreWalkLocator::new(dir.path());
    let ws = callisto_graph::Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let report = callisto_graph::commands::status(
        &ws,
        &callisto_graph::infer::NoInference,
        &callisto_graph::commands::StatusOptions::default(),
    )
    .unwrap();
    let napi: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == callisto_model::DiagnosticCode::NapiTargetAddedNotInMembers)
        .collect();
    assert_eq!(napi.len(), 1, "{:?}", report.diagnostics);
    assert_eq!(napi[0].severity, callisto_model::DiagnosticSeverity::Warning);
}

/// A napi platform package left out of its owner's optionalDependencies would publish as its own package.
#[test]
fn test_status_check_strict_fails_on_a_platform_package_without_owner() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    callisto_fixtures::scaffold_callisto(root);
    fs::write(
        root.join("package.json"),
        r#"{"name":"addon","version":"1.0.0","workspaces":["npm/*"],"napi":{"binaryName":"addon","targets":["aarch64-apple-darwin","x86_64-unknown-linux-gnu"]},"optionalDependencies":{"addon-darwin-arm64":"1.0.0"}}"#,
    )
    .unwrap();
    for (dir, name, os, cpu) in [
        ("darwin-arm64", "addon-darwin-arm64", "darwin", "arm64"),
        ("linux-x64-gnu", "addon-linux-x64-gnu", "linux", "x64"),
    ] {
        fs::create_dir_all(root.join("npm").join(dir)).unwrap();
        fs::write(
            root.join("npm").join(dir).join("package.json"),
            format!(r#"{{"name":"{name}","version":"1.0.0","os":["{os}"],"cpu":["{cpu}"]}}"#),
        )
        .unwrap();
    }
    callisto_fixtures::git::run_git(root, &["add", "."]);
    callisto_fixtures::git::run_git(root, &["commit", "-q", "-m", "initial workspace"]);

    let status = |args: &[&str]| {
        callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
            .args(["--format", "json", "--cwd", root.to_str().unwrap(), "status"])
            .args(args)
            .output()
            .unwrap()
    };
    let lenient = status(&["--check"]);
    assert_eq!(
        lenient.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&lenient.stdout)
    );
    let strict = status(&["--check", "--strict"]);
    assert_eq!(
        strict.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&strict.stdout)
    );
    assert!(String::from_utf8_lossy(&strict.stdout).contains("platform-package-without-owner"));
    // The marker is printed without --strict too: it says what --strict would do.
    assert!(String::from_utf8_lossy(&lenient.stdout).contains("\"errorUnderStrict\""));
}

/// `callisto add --packages unknown-pkg:patch` must return an error when the
/// package name is not present in the workspace, rather than silently writing
/// a changeset that will fail during `callisto version`.
#[test]
fn test_add_unknown_package_name_returns_error() {
    let dir = setup_polyglot_git_repo();
    let root = dir.path();
    let global = global(root);

    callisto_fixtures::scaffold_callisto(&global.cwd);

    // "completely-unknown-pkg" is not in the workspace (workspace has "core-crate" and "@myorg/web-app")
    let result = commands::add::handle(
        AddArgs {
            packages: vec!["cargo/completely-unknown-pkg:patch".to_string()],
            summary: Some("This package does not exist".to_string()),
        },
        &global,
    );

    assert!(
        result.is_err(),
        "add must fail when the specified package does not exist in the workspace"
    );
}
