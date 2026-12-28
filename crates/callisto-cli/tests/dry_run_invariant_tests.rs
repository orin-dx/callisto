//! The uniform `--dry-run` invariant, applied to every write-capable command.
//!
//! Each test below drives one command with `dry_run: true` inside
//! [`assert_no_disk_mutation`], which compares the entire workspace tree
//! (including `.git`, so staging and tagging are covered) before and after.
//! This is deliberately not per-command bespoke: the previous ad hoc
//! assertions each checked one file the author happened to think of, which is
//! exactly how `pre enter`, `pre exit`, and `init` shipped without ever
//! consulting the dry-run flag at all.

use std::fs;

use callisto_cli::cli::{
    AddArgs, GlobalArgs, InitArgs, InitVersioning, OutputFormat, PreArgs, ReleaseCommandArgs, SnapshotArgs, VersionArgs,
};
use callisto_cli::commands;
use callisto_fixtures::dry_run::assert_no_disk_mutation;
use tempfile::tempdir;

use callisto_fixtures::git::run_git as git;

/// A committed Cargo + npm workspace, matching the lifecycle suite's fixture.
fn setup_repo() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();

    callisto_fixtures::git::init_repo(root);

    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/core\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("crates/core/src")).unwrap();
    fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core-crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\ndescription = \"t\"\nlicense = \"MIT\"\n",
    )
    .unwrap();
    fs::write(root.join("crates/core/src/lib.rs"), "pub fn hello() {}\n").unwrap();

    fs::create_dir_all(root.join("packages/web")).unwrap();
    fs::write(
        root.join("packages/web/package.json"),
        "{\n  \"name\": \"@myorg/web-app\",\n  \"version\": \"1.0.0\"\n}\n",
    )
    .unwrap();

    git(root, &["add", "."]);
    git(root, &["commit", "-m", "Initial commit"]);

    dir
}

fn global(root: &std::path::Path, dry_run: bool) -> GlobalArgs {
    GlobalArgs {
        format: OutputFormat::Json,
        cwd: root.to_path_buf(),
        dry_run,
    }
}

/// Brings the workspace to a state with `callisto.toml` and one pending
/// changeset, so `version`/`snapshot` have real work to preview.
fn seed_initialized_workspace(root: &std::path::Path) {
    let real = global(root, false);
    callisto_fixtures::scaffold_callisto(root);
    assert_eq!(
        commands::add::handle(
            AddArgs {
                packages: vec!["cargo/core-crate:minor".to_string()],
                summary: Some("Seeded changeset".to_string()),
            },
            &real,
        )
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "Seed changesets"]);
}

#[test]
fn add_dry_run_writes_nothing() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    assert_no_disk_mutation(root, || {
        assert_eq!(
            commands::add::handle(
                AddArgs {
                    packages: vec!["cargo/core-crate:patch".to_string()],
                    summary: Some("Should not be written".to_string()),
                },
                &global(root, true),
            )
            .unwrap(),
            std::process::ExitCode::SUCCESS
        );
    });
}

#[test]
fn version_dry_run_writes_nothing() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    assert_no_disk_mutation(root, || {
        assert_eq!(
            commands::version::handle(
                VersionArgs {
                    no_refresh_lockfiles: true,
                    strict: false,
                    allow_empty_changesets: false,
                    diff: false,
                    emit_decision: None,
                    emit_preview: None,
                },
                &global(root, true),
            )
            .unwrap(),
            std::process::ExitCode::SUCCESS
        );
    });
}

#[test]
fn snapshot_dry_run_writes_nothing() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    assert_no_disk_mutation(root, || {
        assert_eq!(
            commands::snapshot::handle(
                SnapshotArgs {
                    tag: "canary".to_string(),
                    strict: false,
                },
                &global(root, true),
            )
            .unwrap(),
            std::process::ExitCode::SUCCESS
        );
    });
}

/// Regression: `pre enter` wrote `.changeset/pre.json` unconditionally,
/// never consulting `global.dry_run`.
#[test]
fn pre_enter_dry_run_writes_nothing() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    assert_no_disk_mutation(root, || {
        assert_eq!(
            commands::pre::handle(
                PreArgs::Enter {
                    tag: "beta".to_string(),
                },
                &global(root, true),
            )
            .unwrap(),
            std::process::ExitCode::SUCCESS
        );
    });
}

/// Regression: `pre exit` rewrote an existing `.changeset/pre.json`
/// unconditionally, never consulting `global.dry_run`.
#[test]
fn pre_exit_dry_run_writes_nothing() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    // Establish real pre-mode state first, so `pre exit` has a file to mutate.
    assert_eq!(
        commands::pre::handle(
            PreArgs::Enter {
                tag: "beta".to_string(),
            },
            &global(root, false),
        )
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );

    assert_no_disk_mutation(root, || {
        assert_eq!(
            commands::pre::handle(PreArgs::Exit, &global(root, true)).unwrap(),
            std::process::ExitCode::SUCCESS
        );
    });
}

/// Regression: `init` scaffolded `callisto.toml`, `.changeset/`, and
/// `.changeset/README.md` unconditionally on a first run; `--yes` must not override `--dry-run`.
#[test]
fn init_dry_run_writes_nothing_even_with_yes() {
    let dir = setup_repo();
    let root = dir.path();
    git(
        root,
        &["remote", "add", "origin", "https://github.com/example/core-crate.git"],
    );

    assert_no_disk_mutation(root, || {
        assert_eq!(
            commands::init::handle(
                InitArgs {
                    yes: true,
                    versioning: Some(InitVersioning::Fixed),
                    ..Default::default()
                },
                &global(root, true),
            )
            .unwrap(),
            std::process::ExitCode::SUCCESS
        );
    });
}

/// `release --dry-run` on a dirty worktree prints the plan and changes nothing.
#[test]
fn release_dry_run_writes_nothing() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);
    git(
        root,
        &["remote", "add", "origin", "https://github.com/example/core-crate.git"],
    );
    fs::write(root.join("untracked.txt"), "dirty\n").unwrap();

    assert_no_disk_mutation(root, || {
        assert_eq!(
            commands::release::handle(
                ReleaseCommandArgs {
                    command: None,
                    packages: vec![],
                    receipt: None,
                },
                &global(root, true),
            )
            .unwrap(),
            std::process::ExitCode::SUCCESS
        );
    });
}

/// `snapshot --dry-run --format text` must prefix output with `[DRY-RUN]` so
/// users can distinguish a preview from a real run.
#[test]
fn snapshot_dry_run_text_output_has_dry_run_marker() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    let out = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args([
            "--format",
            "text",
            "--dry-run",
            "--cwd",
            root.to_str().unwrap(),
            "snapshot",
            "--tag",
            "canary",
        ])
        .output()
        .expect("callisto binary should be invocable");

    assert!(
        out.status.success(),
        "snapshot --dry-run should exit 0; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let text = String::from_utf8(out.stdout).expect("stdout is UTF-8");
    assert!(
        text.contains("[DRY-RUN]"),
        "snapshot --dry-run text output should contain [DRY-RUN], got: {text:?}"
    );
}

/// The `preview()` function emits a JSON envelope with seven fields:
/// `schemaVersion`, `command`, `dryRun`, `mode`, `tag`, `path`, `content`.
/// This test runs the real binary for both `pre enter` and `pre exit` under
/// `--dry-run --format json` and asserts every field is present and typed
/// correctly.
#[test]
fn pre_dry_run_json_output_fields_are_correct() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    // --- pre enter --dry-run --format json ---
    let enter_out = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args([
            "--format",
            "json",
            "--dry-run",
            "--cwd",
            root.to_str().unwrap(),
            "pre",
            "enter",
            "beta",
        ])
        .output()
        .expect("callisto binary should be invocable");

    assert!(
        enter_out.status.success(),
        "pre enter --dry-run should exit 0; stderr: {}",
        String::from_utf8_lossy(&enter_out.stderr)
    );

    let enter_text = String::from_utf8(enter_out.stdout).expect("stdout is UTF-8");
    let enter_json: serde_json::Value = serde_json::from_str(&enter_text).expect("dry-run output must be valid JSON");

    assert_eq!(enter_json["schemaVersion"], 1, "schemaVersion should be 1");
    assert_eq!(enter_json["command"], "pre", "command should be \"pre\"");
    assert_eq!(enter_json["dryRun"], true, "dryRun should be true");
    assert_eq!(enter_json["mode"], "pre", "mode should be \"pre\" for enter");
    assert_eq!(enter_json["tag"], "beta", "tag should echo the supplied tag");
    assert_eq!(
        enter_json["path"], ".changeset/pre.json",
        "path should be the relative pre.json path"
    );
    assert!(enter_json["content"].is_string(), "content should be a JSON string");

    // Establish real pre mode so `pre exit` has a file to read.
    assert_eq!(
        commands::pre::handle(
            PreArgs::Enter {
                tag: "beta".to_string(),
            },
            &global(root, false),
        )
        .expect("real pre enter should succeed"),
        std::process::ExitCode::SUCCESS
    );

    // --- pre exit --dry-run --format json ---
    let exit_out = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args([
            "--format",
            "json",
            "--dry-run",
            "--cwd",
            root.to_str().unwrap(),
            "pre",
            "exit",
        ])
        .output()
        .expect("callisto binary should be invocable");

    assert!(
        exit_out.status.success(),
        "pre exit --dry-run should exit 0; stderr: {}",
        String::from_utf8_lossy(&exit_out.stderr)
    );

    let exit_text = String::from_utf8(exit_out.stdout).expect("stdout is UTF-8");
    let exit_json: serde_json::Value = serde_json::from_str(&exit_text).expect("dry-run output must be valid JSON");

    assert_eq!(exit_json["schemaVersion"], 1, "schemaVersion should be 1");
    assert_eq!(exit_json["command"], "pre", "command should be \"pre\"");
    assert_eq!(exit_json["dryRun"], true, "dryRun should be true");
    assert_eq!(exit_json["mode"], "exit", "mode should be \"exit\" for exit");
    assert_eq!(exit_json["tag"], "beta", "tag should be the tag from pre.json");
    assert_eq!(
        exit_json["path"], ".changeset/pre.json",
        "path should be the relative pre.json path"
    );
    assert!(exit_json["content"].is_string(), "content should be a JSON string");
}

#[test]
fn version_dry_run_diff_renders_unified_diff_and_writes_nothing() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    let root_str = root.to_str().unwrap();
    for args in [
        vec!["--format", "text", "--dry-run", "--cwd", root_str, "version", "--diff"],
        vec!["--format", "text", "--cwd", root_str, "version", "--dry-run", "--diff"],
    ] {
        assert_no_disk_mutation(root, || {
            let out = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
                .args(&args)
                .env("NO_COLOR", "1")
                .output()
                .expect("callisto binary should be invocable");

            assert!(
                out.status.success(),
                "version --dry-run --diff ({args:?}) should exit 0; stderr: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let text = String::from_utf8(out.stdout).expect("stdout is UTF-8");
            assert!(text.contains("[DRY-RUN]"), "got:\n{text}");
            assert!(text.contains("--- crates/core/Cargo.toml (original)"), "got:\n{text}");
            assert!(text.contains("+++ crates/core/Cargo.toml (proposed)"), "got:\n{text}");
            assert!(text.contains("-version = \"0.1.0\""), "got:\n{text}");
            assert!(text.contains("+version = \"0.2.0\""), "got:\n{text}");
            assert!(text.contains("--- crates/core/CHANGELOG.md (original)"), "got:\n{text}");
            assert!(text.contains("+## 0.2.0"), "got:\n{text}");
            assert!(text.contains("@@ "), "unified hunk header expected, got:\n{text}");
            assert!(
                !text.contains("\x1b["),
                "NO_COLOR must strip ANSI escapes, got:\n{text}"
            );
        });
    }
}

#[test]
fn version_diff_without_dry_run_exits_2() {
    let dir = setup_repo();
    let root = dir.path();
    seed_initialized_workspace(root);

    assert_no_disk_mutation(root, || {
        let out = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
            .args(["--cwd", root.to_str().unwrap(), "version", "--diff"])
            .output()
            .expect("callisto binary should be invocable");

        assert_eq!(
            out.status.code(),
            Some(2),
            "version --diff without --dry-run must exit 2; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("--dry-run"),
            "stderr should mention --dry-run, got:\n{stderr}"
        );
    });
}
