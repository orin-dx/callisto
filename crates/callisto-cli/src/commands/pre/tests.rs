use std::path::Path;

use callisto_model::{CommandError, CommandOutput, CommandRunner};

use super::{handle, stage_pre_json};
use crate::cli::{GlobalArgs, OutputFormat, PreArgs};

/// `pre enter --dry-run --format text` must not write `.changeset/pre.json`
/// and must still succeed, rendering the preview via the Text branch
/// (the Json branch is already covered by other callers of `preview`).
#[test]
fn handle_enter_dry_run_text_format_previews_without_writing() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    callisto_fixtures::git::init_repo(root);
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let global = GlobalArgs {
        format: OutputFormat::Text,
        cwd: root.to_path_buf(),
        dry_run: true,
    };

    let result = handle(
        PreArgs::Enter {
            tag: "beta".to_string(),
        },
        &global,
    );
    assert!(result.is_ok(), "expected Ok, got: {result:?}");
    assert_eq!(result.unwrap(), std::process::ExitCode::SUCCESS);
    assert!(
        !root.join(".changeset/pre.json").exists(),
        "dry-run must not write pre.json"
    );
}

/// A tag that cannot be part of a version fails at `pre enter` with E324 and leaves `pre.json` untouched.
#[test]
fn handle_enter_rejects_an_invalid_tag_and_writes_nothing() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    callisto_fixtures::git::init_repo(root);
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    let global = GlobalArgs {
        format: OutputFormat::Text,
        cwd: root.to_path_buf(),
        dry_run: false,
    };

    for tag in ["bad tag!", "x/y", "a..b", ".a", "a."] {
        let err = handle(PreArgs::Enter { tag: tag.to_string() }, &global).expect_err(tag);
        assert!(
            matches!(
                err,
                crate::error::CliError::Graph(callisto_graph::GraphError::TagInvalid { .. })
            ),
            "{tag}: {err:?}"
        );
        assert!(!root.join(".changeset/pre.json").exists(), "{tag}: wrote pre.json");
    }
    // An empty tag keeps its own earlier error.
    let err = handle(PreArgs::Enter { tag: String::new() }, &global).expect_err("empty");
    assert!(matches!(err, crate::error::CliError::PreTagEmpty), "{err:?}");
    assert!(!root.join(".changeset/pre.json").exists());

    for tag in ["beta.1", "rc.2"] {
        let tmp = tempfile::TempDir::new().unwrap();
        callisto_fixtures::git::init_repo(tmp.path());
        std::fs::write(
            tmp.path().join("Cargo.toml"),
            "[workspace]\nmembers = []\nresolver = \"2\"\n",
        )
        .unwrap();
        std::fs::write(tmp.path().join("callisto.toml"), "").unwrap();
        let g = GlobalArgs {
            format: OutputFormat::Text,
            cwd: tmp.path().to_path_buf(),
            dry_run: false,
        };
        assert_eq!(
            handle(PreArgs::Enter { tag: tag.to_string() }, &g).expect(tag),
            std::process::ExitCode::SUCCESS
        );
        let written = std::fs::read_to_string(tmp.path().join(".changeset/pre.json")).unwrap();
        assert_eq!(callisto_model::format::parse_pre_json(&written).unwrap().tag, tag);
    }

    let existing =
        "{\n  \"mode\": \"exit\",\n  \"tag\": \"beta\",\n  \"initialVersions\": {},\n  \"changesets\": []\n}\n";
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join(".changeset/pre.json"), existing).unwrap();
    handle(
        PreArgs::Enter {
            tag: "bad tag!".to_string(),
        },
        &global,
    )
    .expect_err("bad tag");
    assert_eq!(
        std::fs::read_to_string(root.join(".changeset/pre.json")).unwrap(),
        existing
    );

    assert_eq!(
        handle(
            PreArgs::Enter {
                tag: "pr-42".to_string(),
            },
            &global,
        )
        .expect("valid tag"),
        std::process::ExitCode::SUCCESS
    );
    let written = std::fs::read_to_string(root.join(".changeset/pre.json")).unwrap();
    assert_eq!(callisto_model::format::parse_pre_json(&written).unwrap().tag, "pr-42");
}

/// After `pre enter` -> `pre exit`, a second `pre enter` with a new tag must succeed (not the old
/// "already in pre-release mode" error) and must carry the recorded changesets forward under the
/// new tag rather than resetting to an empty list.
#[test]
fn handle_enter_after_exit_succeeds_and_keeps_changesets() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    callisto_fixtures::git::init_repo(root);
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(
        root.join(".changeset/pre.json"),
        r#"{
  "mode": "exit",
  "tag": "beta",
  "initialVersions": {
    "a": "1.0.0"
  },
  "changesets": [
    "cool-dragons-fly"
  ]
}
"#,
    )
    .unwrap();

    let global = GlobalArgs {
        format: OutputFormat::Text,
        cwd: root.to_path_buf(),
        dry_run: false,
    };

    let result = handle(PreArgs::Enter { tag: "rc".to_string() }, &global);
    assert!(result.is_ok(), "expected Ok, got: {result:?}");

    let written = std::fs::read_to_string(root.join(".changeset/pre.json")).unwrap();
    let state = callisto_model::format::parse_pre_json(&written).unwrap();
    assert_eq!(state.mode, callisto_model::format::PreMode::Pre);
    assert_eq!(state.tag, "rc");
    assert_eq!(state.changesets(), Some(&vec!["cool-dragons-fly".to_string()]));
    assert_eq!(state.initial_versions().unwrap()["a"].raw(), "1.0.0");
}

/// Resuming an exited `pre.json` with `pre enter` preserves its BOM, CRLF line endings, indentation, and v3 shape.
#[test]
fn handle_enter_resume_preserves_bom_crlf_indent_and_v3_shape() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    callisto_fixtures::git::init_repo(root);
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    let original = "\u{FEFF}{\r\n    \"mode\": \"exit\",\r\n    \"tag\": \"beta\"\r\n}\r\n";
    std::fs::write(root.join(".changeset/pre.json"), original).unwrap();

    let global = GlobalArgs {
        format: OutputFormat::Text,
        cwd: root.to_path_buf(),
        dry_run: false,
    };

    assert_eq!(
        handle(PreArgs::Enter { tag: "rc".to_string() }, &global).unwrap(),
        std::process::ExitCode::SUCCESS
    );

    let written = std::fs::read_to_string(root.join(".changeset/pre.json")).unwrap();
    assert_eq!(
        written,
        "\u{FEFF}{\r\n    \"mode\": \"pre\",\r\n    \"tag\": \"rc\"\r\n}\r\n"
    );
}

/// `pre enter` while `pre.json`'s mode is already `pre` must fail with the typed
/// `PreAlreadyActive` diagnostic, not a raw string error.
#[test]
fn handle_enter_while_mode_pre_returns_typed_pre_already_active() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    callisto_fixtures::git::init_repo(root);
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(
        root.join(".changeset/pre.json"),
        r#"{"mode": "pre", "tag": "beta", "initialVersions": {}, "changesets": []}"#,
    )
    .unwrap();

    let global = GlobalArgs {
        format: OutputFormat::Text,
        cwd: root.to_path_buf(),
        dry_run: false,
    };

    let result = handle(PreArgs::Enter { tag: "rc".to_string() }, &global);
    assert!(
        matches!(result, Err(crate::error::CliError::PreAlreadyActive)),
        "expected PreAlreadyActive, got: {result:?}"
    );
}

/// `pre exit` with no `.changeset/pre.json` on disk must fail with the typed
/// `PreNotActive` diagnostic, not a raw I/O error.
#[test]
fn handle_exit_with_no_pre_json_returns_typed_pre_not_active() {
    let tmp = tempfile::TempDir::new().unwrap();
    let root = tmp.path();
    callisto_fixtures::git::init_repo(root);
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let global = GlobalArgs {
        format: OutputFormat::Text,
        cwd: root.to_path_buf(),
        dry_run: false,
    };

    let result = handle(PreArgs::Exit, &global);
    assert!(
        matches!(result, Err(crate::error::CliError::PreNotActive)),
        "expected PreNotActive, got: {result:?}"
    );
}

/// `pre exit` must surface a `CliError::Io` (not panic) when the workspace
/// root cannot even be canonicalized, mirroring `workspace::load_workspace`'s
/// nonexistent-cwd contract.
#[test]
fn handle_exit_reports_io_error_for_a_nonexistent_cwd() {
    let global = GlobalArgs {
        format: OutputFormat::Text,
        cwd: std::path::PathBuf::from("/nonexistent/definitely-not-a-real-path-abc123"),
        dry_run: false,
    };

    match handle(PreArgs::Exit, &global) {
        Err(crate::error::CliError::Io { path, .. }) => {
            assert_eq!(path, Some(global.cwd.clone()));
        }
        other => panic!("expected CliError::Io, got: {other:?}"),
    }
}

/// A `git add` failure echoing an authenticated GitHub remote URL (the
/// realistic CI shape: `https://x-access-token:TOKEN@github.com/...`)
/// must not leak the credential into the resulting `CliError`.
#[test]
fn stage_pre_json_failure_redacts_credential_from_error() {
    struct LeakyGitRunner;
    impl CommandRunner for LeakyGitRunner {
        fn run(&self, _program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
            Ok(CommandOutput {
                exit_code: Some(128),
                stdout: String::new(),
                stderr: "fatal: unable to access 'https://x-access-token:ghs_leaked_secret@github.com/org/repo.git/': The requested URL returned error: 403".to_string(),
            })
        }

        fn run_with_stdin(
            &self,
            program: &str,
            args: &[&str],
            cwd: &std::path::Path,
            _stdin: &[u8],
        ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
            self.run(program, args, cwd)
        }
    }

    let permit = callisto_model::ApplyPermit::granted_unless_dry_run(false).expect("real run permit");
    let err = stage_pre_json(
        &LeakyGitRunner,
        Path::new("."),
        Path::new(".changeset/pre.json"),
        &permit,
    )
    .expect_err("git add failure must surface as an Err");
    let rendered = format!("{err}");
    assert!(
        !rendered.contains("ghs_leaked_secret"),
        "credential must not survive redaction, got: {rendered}"
    );
    assert!(rendered.contains("[REDACTED]"), "got: {rendered}");
}
