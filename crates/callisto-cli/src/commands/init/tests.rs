use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;

use callisto_model::{CommandError, CommandOutput};

use super::*;

#[derive(Clone, Default)]
struct Shared(Rc<RefCell<Vec<u8>>>);

impl Shared {
    fn text(&self) -> String {
        String::from_utf8(self.0.borrow().clone()).unwrap()
    }
}

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

enum Answer {
    Select(usize),
    Confirm(bool),
    Input(&'static str),
}

/// Answers in order; records each prompt with how much output preceded it.
struct Scripted {
    answers: VecDeque<Answer>,
    asked: Vec<(String, Option<String>)>,
    output: Shared,
    output_at_first_prompt: Option<String>,
}

impl Scripted {
    fn new(answers: Vec<Answer>, output: &Shared) -> Self {
        Scripted {
            answers: answers.into(),
            asked: Vec::new(),
            output: output.clone(),
            output_at_first_prompt: None,
        }
    }

    fn next(&mut self, prompt: &str, default: Option<&str>) -> Answer {
        self.output_at_first_prompt.get_or_insert_with(|| self.output.text());
        self.asked.push((prompt.to_owned(), default.map(str::to_owned)));
        self.answers
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected prompt `{prompt}`"))
    }

    fn prompts(&self) -> Vec<&str> {
        self.asked.iter().map(|(prompt, _)| prompt.as_str()).collect()
    }
}

impl Prompter for Scripted {
    fn select(&mut self, prompt: &str, _: &[String]) -> Result<usize, CliError> {
        match self.next(prompt, None) {
            Answer::Select(index) => Ok(index),
            _ => panic!("`{prompt}` is not a select"),
        }
    }
    fn pick(&mut self, prompt: &str, items: &[String], _: crate::tty::NameLookup<'_>) -> Result<usize, CliError> {
        self.select(prompt, items)
    }
    fn confirm(&mut self, prompt: &str, default: bool) -> Result<bool, CliError> {
        match self.next(prompt, Some(&default.to_string())) {
            Answer::Confirm(answer) => Ok(answer),
            _ => panic!("`{prompt}` is not a confirm"),
        }
    }
    fn input(&mut self, prompt: &str, default: Option<&str>) -> Result<String, CliError> {
        match self.next(prompt, default) {
            Answer::Input(answer) => Ok(answer.to_owned()),
            _ => panic!("`{prompt}` is not an input"),
        }
    }
}

use callisto_fixtures::git::run_git as git;

/// A Cargo workspace: `bins` binary crates (`app`, `tool`) plus library `core`, with `origin`.
fn workspace(bins: usize) -> tempfile::TempDir {
    workspace_with_origin(bins, true)
}

/// Same workspace shape as [`workspace`], with no `origin` remote configured.
fn workspace_without_origin(bins: usize) -> tempfile::TempDir {
    workspace_with_origin(bins, false)
}

fn workspace_with_origin(bins: usize, origin: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut members = vec!["core"];
    members.extend(["app", "tool"].into_iter().take(bins));
    let list: Vec<String> = members.iter().map(|member| format!("\"{member}\"")).collect();
    std::fs::write(
        root.join("Cargo.toml"),
        format!("[workspace]\nmembers = [{}]\nresolver = \"2\"\n", list.join(", ")),
    )
    .unwrap();
    for member in members {
        std::fs::create_dir_all(root.join(member).join("src")).unwrap();
        std::fs::write(
            root.join(member).join("Cargo.toml"),
            format!("[package]\nname = \"{member}\"\nversion = \"1.0.0\"\nedition = \"2021\"\ndescription = \"x\"\nlicense = \"MIT\"\n"),
        )
        .unwrap();
        let source = if member == "core" { "lib.rs" } else { "main.rs" };
        std::fs::write(root.join(member).join("src").join(source), "\n").unwrap();
    }
    callisto_fixtures::git::init_repo(root);
    if origin {
        git(
            root,
            &["remote", "add", "origin", "https://github.com/example/tools.git"],
        );
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "fixture"]);
    dir
}

fn global(root: &Path, format: OutputFormat, dry_run: bool) -> GlobalArgs {
    GlobalArgs {
        format,
        cwd: root.to_path_buf(),
        dry_run,
    }
}

struct Run {
    result: Result<ExitCode, CliError>,
    out: String,
    err: String,
    prompter: Scripted,
}

fn run_init(root: &Path, args: InitArgs, interactive: bool, answers: Vec<Answer>, dry_run: bool) -> Run {
    run_init_with_runner(root, args, interactive, answers, dry_run, &FixtureCliRunner)
}

fn run_init_with_runner<R: CommandRunner>(
    root: &Path,
    args: InitArgs,
    interactive: bool,
    answers: Vec<Answer>,
    dry_run: bool,
    runner: &R,
) -> Run {
    let out = Shared::default();
    let err = Shared::default();
    let mut prompter = Scripted::new(answers, &out);
    let result = run(
        args,
        &global(root, OutputFormat::Text, dry_run),
        interactive.then(crate::tty::Prompts::for_tests),
        &mut prompter,
        &mut out.clone(),
        &mut err.clone(),
        runner,
    );
    Run {
        result,
        out: out.text(),
        err: err.text(),
        prompter,
    }
}

fn yes(versioning: InitVersioning) -> InitArgs {
    InitArgs {
        yes: true,
        versioning: Some(versioning),
        ..Default::default()
    }
}

fn config(root: &Path) -> String {
    std::fs::read_to_string(root.join("callisto.toml")).unwrap()
}

#[test]
fn an_init_with_no_settings_says_the_defaults_apply_instead_of_printing_an_empty_file() {
    let dir = workspace(1);
    let run = run_init(dir.path(), yes(InitVersioning::Independent), false, vec![], false);
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert!(
        run.out
            .contains("callisto.toml: no settings needed, the defaults apply."),
        "{}",
        run.out
    );
    assert!(!run.out.contains("# callisto configuration"), "{}", run.out);
}

#[test]
fn init_makes_the_git_toplevel_the_root_of_a_repository_whose_manifests_are_all_in_subdirectories() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("core/src")).unwrap();
    std::fs::write(
        root.join("core/Cargo.toml"),
        "[package]\nname = \"core\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("core/src/lib.rs"), "\n").unwrap();
    callisto_fixtures::git::init_repo(root);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "fixture"]);

    let run = run_init(root, yes(InitVersioning::Independent), false, vec![], false);
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert!(root.join("callisto.toml").exists());
    assert!(run.out.contains("cargo/core 1.0.0"), "{}", run.out);
}

#[test]
fn init_in_a_repository_with_no_packages_still_reports_no_workspace_root() {
    let dir = tempfile::tempdir().unwrap();
    callisto_fixtures::git::init_repo(dir.path());

    let run = run_init(dir.path(), yes(InitVersioning::Independent), false, vec![], false);
    let error = run.result.unwrap_err();
    assert!(
        matches!(&error, CliError::Locate(LocateError::WorkspaceRootNotFound { .. })),
        "{error}"
    );
    assert!(nothing_written(dir.path()));
}

fn nothing_written(root: &Path) -> bool {
    !root.join("callisto.toml").exists()
        && !root.join(".changeset").exists()
        && !root.join(".github/workflows/callisto-release.yml").exists()
}

// Facts precede the only questions. One package is not asked how to version: fixed and independent are the same.
#[test]
fn interactive_run_for_one_package_skips_versioning_and_defaults_the_workflow_to_yes() {
    let dir = workspace(0);
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Confirm(false), Answer::Confirm(true)],
        false,
    );
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert_eq!(run.prompter.prompts(), [WORKFLOW_PROMPT, WRITE_PROMPT]);
    assert_eq!(run.prompter.asked[0].1.as_deref(), Some("true"), "defaults to Y");
    let before = run.prompter.output_at_first_prompt.clone().unwrap();
    for fact in [
        "ecosystems: cargo",
        "origin: https://github.com/example/tools.git",
        "cargo/core 1.0.0 (last tag: none)",
    ] {
        assert!(before.contains(fact), "`{fact}` before the first question:\n{before}");
    }
    assert!(
        !config(dir.path()).contains("[[fixed-group]]"),
        "independent by default"
    );
    assert!(dir.path().join(".changeset/README.md").exists());
    assert!(run.out.contains("Initialized callisto configuration"));
}

// `--yes` alone is enough: packages version independently and the workflow is written for a GitHub origin.
#[test]
fn yes_alone_versions_independently_and_writes_the_workflow() {
    let dir = workspace(0);
    let args = InitArgs {
        yes: true,
        ..Default::default()
    };
    let run = run_init_with_runner(
        dir.path(),
        args,
        false,
        vec![],
        false,
        &fake_ls_remote(env!("CARGO_PKG_VERSION")),
    );
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(run.prompter.asked.is_empty());
    assert!(!config(dir.path()).contains("[[fixed-group]]"));
    assert!(dir.path().join(".github/workflows/callisto-release.yml").exists());
    assert!(run.out.contains("Next steps"), "{}", run.out);
    assert!(run.out.contains("callisto add"), "{}", run.out);
    assert!(run.out.contains(ACTIONS_PR_SETTING), "{}", run.out);
    assert!(run.out.contains("gh secret set CARGO_REGISTRY_TOKEN\n"), "{}", run.out);
    assert!(
        run.out.contains("https://github.com/example/tools/settings/actions\n"),
        "{}",
        run.out
    );
    assert!(!run.out.contains("trusted publishing"), "{}", run.out);
}

/// The repository setting the generated workflow needs to open its release PR.
const ACTIONS_PR_SETTING: &str = "Allow GitHub Actions to create and approve pull requests";

// Without a workflow `init` still says what to do next, and leaves out the steps only a workflow needs.
#[test]
fn next_steps_follow_every_write_and_name_workflow_settings_only_with_a_workflow() {
    let offline = workspace(0);
    let skipped = InitArgs {
        yes: true,
        ..Default::default()
    };
    let unbuilt = run_init_with_runner(
        offline.path(),
        skipped,
        false,
        vec![],
        false,
        &FakeLsRemote { stdout: "" },
    );
    let declined = workspace(0);
    let no_workflow = InitArgs {
        yes: true,
        no_workflow: true,
        ..Default::default()
    };
    let declined = run_init(declined.path(), no_workflow, false, vec![], false);
    for run in [unbuilt, declined] {
        assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
        assert!(run.out.contains("Next steps"), "{}", run.out);
        assert!(run.out.contains("callisto version --dry-run"), "{}", run.out);
        assert!(!run.out.contains(ACTIONS_PR_SETTING), "{}", run.out);
        assert!(!run.out.contains("repository secrets"), "{}", run.out);
    }
}

// The unrequested workflow never fails `init`: with the release tag unresolvable it is skipped with a warning.
#[test]
fn an_unrequested_workflow_that_cannot_be_built_is_skipped_not_fatal() {
    let dir = workspace(0);
    let args = InitArgs {
        yes: true,
        ..Default::default()
    };
    let run = run_init_with_runner(dir.path(), args, false, vec![], false, &FakeLsRemote { stdout: "" });
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(dir.path().join("callisto.toml").exists());
    assert!(!dir.path().join(".github/workflows/callisto-release.yml").exists());
    assert!(run.err.contains("Skipping the GitHub Actions workflow"), "{}", run.err);
}

// The retry the skipped-workflow note advertises works: `--workflow` adds the workflow and leaves `callisto.toml` alone.
#[test]
fn the_advertised_workflow_retry_writes_only_the_workflow() {
    let dir = workspace(0);
    let first = InitArgs {
        yes: true,
        ..Default::default()
    };
    let run = run_init_with_runner(dir.path(), first, false, vec![], false, &FakeLsRemote { stdout: "" });
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(
        run.err.contains("Run `callisto init --workflow` to retry."),
        "{}",
        run.err
    );
    let config = std::fs::read_to_string(dir.path().join("callisto.toml")).unwrap();

    let retry = InitArgs {
        workflow: true,
        ..Default::default()
    };
    let run = run_init_with_runner(
        dir.path(),
        retry,
        false,
        vec![],
        false,
        &fake_ls_remote(env!("CARGO_PKG_VERSION")),
    );
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(workflow_file(dir.path()).contains("callisto-action@"));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("callisto.toml")).unwrap(),
        config
    );
    assert!(run.out.contains("Next steps"), "{}", run.out);
    assert!(run.out.contains(ACTIONS_PR_SETTING), "{}", run.out);
    assert!(!run.out.contains("Initialized callisto configuration"), "{}", run.out);
    assert!(run.out.contains("Wrote "), "{}", run.out);
}

// An existing config without `--workflow` is still refused.
#[test]
fn an_initialized_workspace_without_the_workflow_flag_is_refused() {
    let dir = workspace(0);
    std::fs::write(dir.path().join("callisto.toml"), "# existing\n").unwrap();
    let error = run_init(dir.path(), yes(InitVersioning::Independent), false, vec![], false)
        .result
        .unwrap_err();
    assert!(
        matches!(error, CliError::Graph(GraphError::InitAlreadyInitialized { .. })),
        "{error}"
    );
}

// An origin that is not on GitHub gets no workflow unasked.
#[test]
fn a_non_github_origin_gets_no_unrequested_workflow() {
    let dir = workspace(0);
    git(
        dir.path(),
        &[
            "remote",
            "set-url",
            "origin",
            "https://gitlab.example.com/example/tools.git",
        ],
    );
    let args = InitArgs {
        yes: true,
        ..Default::default()
    };
    assert_eq!(
        run_init(dir.path(), args, false, vec![], false).result.unwrap(),
        std::process::ExitCode::SUCCESS
    );
    assert!(!dir.path().join(".github/workflows/callisto-release.yml").exists());
}

// A supplied flag pre-answers its question on a TTY.
#[test]
fn a_supplied_flag_skips_its_question() {
    let dir = workspace(0);
    let run = run_init(
        dir.path(),
        InitArgs {
            versioning: Some(InitVersioning::Independent),
            ..Default::default()
        },
        true,
        vec![Answer::Confirm(false), Answer::Confirm(true)],
        false,
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert_eq!(run.prompter.prompts(), [WORKFLOW_PROMPT, WRITE_PROMPT]);
    assert_eq!(config(dir.path()), "# callisto configuration\n");
}

// The ship question appears only with binaries; declining writes no [release].
#[test]
fn declining_to_ship_binaries_writes_no_release() {
    let dir = workspace(1);
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![
            Answer::Select(0),
            Answer::Confirm(false),
            Answer::Confirm(false),
            Answer::Confirm(true),
        ],
        false,
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert_eq!(
        run.prompter.prompts(),
        [VERSIONING_PROMPT, SHIP_PROMPT, WORKFLOW_PROMPT, WRITE_PROMPT]
    );
    assert_eq!(run.prompter.asked[1].1.as_deref(), Some("false"), "defaults to N");
    assert!(!config(dir.path()).contains("[release]"));
}

// Product and targets (empty re-asks); the forge repository is origin's and is not asked.
#[test]
fn shipping_binaries_asks_product_and_targets() {
    let dir = workspace(2);
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![
            Answer::Select(0),
            Answer::Confirm(true),
            Answer::Select(1),
            Answer::Input(" , "),
            Answer::Input("x86_64-unknown-linux-gnu, x86_64-pc-windows-msvc"),
            Answer::Confirm(false),
            Answer::Confirm(true),
        ],
        false,
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert_eq!(
        run.prompter.prompts(),
        [
            VERSIONING_PROMPT,
            SHIP_PROMPT,
            PRODUCT_PROMPT,
            TARGETS_PROMPT,
            TARGETS_PROMPT,
            WORKFLOW_PROMPT,
            WRITE_PROMPT
        ]
    );
    let written = config(dir.path());
    assert!(written.contains("[release]\nproduct-package = \"cargo/tool\"\ntargets = [\"x86_64-unknown-linux-gnu\"]\nasset-name = \"tool-{target}.tar.gz\""));
    assert!(written.contains("asset-name = \"tool-x86_64-pc-windows-msvc.zip\""));
    assert!(
        run.out.contains("upload tool-x86_64-unknown-linux-gnu.tar.gz"),
        "{}",
        run.out
    );
}

// A comma-separated answer with an empty entry errors naming it, rather than
// silently dropping it, and re-asking only kicks in when the whole answer is blank.
#[test]
fn interactive_target_with_empty_entry_errors_without_writing() {
    let dir = workspace(1);
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![
            Answer::Select(0),
            Answer::Confirm(true),
            Answer::Input("x86_64-unknown-linux-gnu,,x86_64-pc-windows-msvc"),
        ],
        false,
    );
    let error = run.result.unwrap_err();
    assert!(error.to_string().contains("target `` is invalid"), "{error}");
    assert!(nothing_written(dir.path()));
}

// A repeated triple errors without writing.
#[test]
fn repeated_interactive_target_errors() {
    let dir = workspace(1);
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![
            Answer::Select(0),
            Answer::Confirm(true),
            Answer::Input("x86_64-unknown-linux-gnu, x86_64-unknown-linux-gnu"),
        ],
        false,
    );
    let error = run.result.unwrap_err();
    assert!(error.to_string().contains("`x86_64-unknown-linux-gnu`"), "{error}");
    assert!(nothing_written(dir.path()));
}

#[test]
fn declining_the_preview_writes_nothing() {
    let dir = workspace(0);
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Confirm(false), Answer::Confirm(false)],
        false,
    );
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(run.out.contains(crate::tty::CANCELLED), "{}", run.out);
    assert!(nothing_written(dir.path()));
}

#[test]
fn an_existing_config_errors() {
    let dir = workspace(0);
    std::fs::write(dir.path().join("callisto.toml"), "# existing\n").unwrap();
    let error = run_init(dir.path(), yes(InitVersioning::Fixed), false, vec![], false)
        .result
        .unwrap_err();
    assert!(error.to_string().contains("already initialized"), "{error}");
    assert!(!dir.path().join(".changeset").exists());
}

#[test]
fn non_tty_without_yes_names_yes() {
    let dir = workspace(0);
    let error = run_init(dir.path(), InitArgs::default(), false, vec![], false)
        .result
        .unwrap_err();
    assert!(matches!(&error, CliError::InitRequiresYes { missing } if missing == &["--yes"]));
    assert!(error.to_string().contains("--yes"), "{error}");
    assert!(nothing_written(dir.path()));
}

// Shipping binaries needs a GitHub origin: the release goes to origin's repository, so a config written against
// another host would fail later with E198.
#[test]
fn shipping_binaries_with_a_non_github_origin_errors_without_writing() {
    let dir = workspace(1);
    git(
        dir.path(),
        &["remote", "set-url", "origin", "https://example.com/o/tools.git"],
    );
    let args = InitArgs {
        artifact_targets: vec!["x86_64-unknown-linux-gnu".to_owned()],
        ..yes(InitVersioning::Independent)
    };
    let error = run_init(dir.path(), args, false, vec![], false).result.unwrap_err();
    assert!(
        matches!(&error, CliError::Graph(GraphError::ReleaseForgeRepositoryMissing)),
        "{error}"
    );
    assert!(nothing_written(dir.path()));

    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Select(0), Answer::Confirm(true)],
        false,
    );
    assert!(
        matches!(
            &run.result,
            Err(CliError::Graph(GraphError::ReleaseForgeRepositoryMissing))
        ),
        "{:?}",
        run.result
    );
    assert!(nothing_written(dir.path()));
}

// Several binary packages need --product-package; with targets given and no --yes it is named beside --yes.
#[test]
fn non_tty_without_yes_names_the_product_package_flag_too() {
    let dir = workspace(2);
    let args = InitArgs {
        artifact_targets: vec!["x86_64-unknown-linux-gnu".to_owned()],
        ..InitArgs::default()
    };
    let error = run_init(dir.path(), args, false, vec![], false).result.unwrap_err();
    assert!(
        matches!(&error, CliError::InitRequiresYes { missing } if missing == &["--yes", "--product-package"]),
        "{error}"
    );
    assert!(nothing_written(dir.path()));
}

#[test]
fn yes_with_targets_requires_product() {
    let dir = workspace(2);
    let missing = |args| match run_init(dir.path(), args, false, vec![], false).result.unwrap_err() {
        CliError::InitMissingFlags { missing } => missing,
        other => panic!("{other}"),
    };
    assert_eq!(
        missing(InitArgs {
            artifact_targets: vec!["x86_64-unknown-linux-gnu".to_owned()],
            ..yes(InitVersioning::Fixed)
        }),
        ["--product-package"]
    );
    assert!(nothing_written(dir.path()));
}

// --yes without --artifact-target opts out of shipping.
#[test]
fn yes_without_targets_ships_nothing() {
    let dir = workspace(1);
    assert_eq!(
        run_init(dir.path(), yes(InitVersioning::Independent), false, vec![], false)
            .result
            .unwrap(),
        std::process::ExitCode::SUCCESS
    );
    assert!(!config(dir.path()).contains("[release]"));
}

fn with_targets(targets: &[&str]) -> InitArgs {
    InitArgs {
        artifact_targets: targets.iter().map(|target| (*target).to_owned()).collect(),
        ..yes(InitVersioning::Independent)
    }
}

#[test]
fn invalid_binary_flags_error_without_writing() {
    let one = workspace(1);
    for (args, expected) in [
        (
            with_targets(&["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"]),
            "`x86_64-unknown-linux-gnu`",
        ),
        (with_targets(&[""]), "target `` is invalid"),
        (
            with_targets(&["x86_64-unknown-linux-gnu", "", "x86_64-pc-windows-msvc"]),
            "target `` is invalid",
        ),
        (
            InitArgs {
                product_package: Some("cargo/core".to_owned()),
                ..with_targets(&["x86_64-unknown-linux-gnu"])
            },
            "product package `cargo/core` is invalid",
        ),
        (
            InitArgs {
                product_package: Some("cargo/missing".to_owned()),
                ..with_targets(&["x86_64-unknown-linux-gnu"])
            },
            "product package `cargo/missing` is invalid",
        ),
        (
            InitArgs {
                product_package: Some("app".to_owned()),
                ..with_targets(&["x86_64-unknown-linux-gnu"])
            },
            "--product-package: `app` does not name its ecosystem",
        ),
        (
            InitArgs {
                product_package: Some("cargo:app".to_owned()),
                ..with_targets(&["x86_64-unknown-linux-gnu"])
            },
            "--product-package: `cargo:app` uses the colon form",
        ),
    ] {
        let error = run_init(one.path(), args, false, vec![], false).result.unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert!(nothing_written(one.path()));
    }
    let none = workspace(0);
    let error = run_init(
        none.path(),
        with_targets(&["x86_64-unknown-linux-gnu"]),
        false,
        vec![],
        false,
    )
    .result
    .unwrap_err();
    assert!(
        error.to_string().contains("no package produces a binary artifact"),
        "{error}"
    );
    assert!(nothing_written(none.path()));
}

#[test]
fn unsupported_registry_executable_artifact_fails_before_writing() {
    let dir = workspace(0);
    std::fs::create_dir_all(dir.path().join("tool")).unwrap();
    std::fs::write(
        dir.path().join("tool/package.json"),
        r#"{"name":"tool","version":"1.0.0","bin":{"tool":"cli.js"}}"#,
    )
    .unwrap();
    let args = InitArgs {
        product_package: Some("npm/tool".to_owned()),
        ..with_targets(&["x86_64-unknown-linux-gnu"])
    };
    let error = run_init(dir.path(), args, false, vec![], false).result.unwrap_err();
    assert!(
        error.to_string().contains("npm/tool") && error.to_string().contains("npm"),
        "{error}"
    );
    assert!(nothing_written(dir.path()));
}

#[test]
fn registry_executable_can_be_initialized_without_artifact_generation() {
    let dir = workspace(0);
    std::fs::create_dir_all(dir.path().join("tool")).unwrap();
    std::fs::write(
        dir.path().join("tool/package.json"),
        r#"{"name":"tool","version":"1.0.0","bin":{"tool":"cli.js"}}"#,
    )
    .unwrap();
    let run = run_init(dir.path(), yes(InitVersioning::Independent), false, vec![], false);
    assert!(run.result.is_ok(), "{}", run.out);
    assert!(!config(dir.path()).contains("[release]"));
}

// --product-package is validated up front, before facts are even
// detected: dropped silently without --artifact-target is the bug this rejects.
#[test]
fn product_without_artifact_target_errors_up_front() {
    let dir = workspace(2);
    let args = InitArgs {
        product_package: Some("app".to_owned()),
        ..yes(InitVersioning::Independent)
    };
    let error = run_init(dir.path(), args, false, vec![], false).result.unwrap_err();
    assert!(
        matches!(&error, CliError::InitFlagRequiresArtifactTarget { .. }),
        "{error}"
    );
    assert!(
        error.to_string().contains("only applies with --artifact-target"),
        "{error}"
    );
    assert!(nothing_written(dir.path()));
}

// No `origin`: init still writes the config, with a warning diagnostic, and skips the
// shipping-binaries question entirely (even with binary packages present).
#[test]
fn missing_origin_writes_config_with_warning_and_skips_shipping() {
    let dir = workspace_without_origin(1);
    let out = Shared::default();
    let err = Shared::default();
    run_with_json(dir.path(), yes(InitVersioning::Independent), false, &out, &err);
    let report: serde_json::Value = serde_json::from_str(&out.text()).unwrap();
    assert_eq!(report["initialized"], true);
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|d| d["code"] == "init-origin-missing" && d["severity"] == "warning"),
        "{report}"
    );
    assert!(dir.path().join("callisto.toml").exists());

    // Interactively, with a binary package present, the ship question is never asked.
    let interactive_dir = workspace_without_origin(1);
    let run = run_init(
        interactive_dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Select(0), Answer::Confirm(true)],
        false,
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert_eq!(run.prompter.prompts(), [VERSIONING_PROMPT, WRITE_PROMPT]);
    assert!(!config(interactive_dir.path()).contains("[release]"));
}

// `--workflow` and `--artifact-target` each require `origin`; both error up front, naming it.
#[test]
fn workflow_or_artifact_target_without_origin_errors() {
    let workflow_dir = workspace_without_origin(0);
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let error = run_init(workflow_dir.path(), args, false, vec![], false)
        .result
        .unwrap_err();
    assert!(
        matches!(&error, CliError::InitFlagRequiresOrigin { flag, .. } if *flag == "workflow"),
        "{error}"
    );
    assert!(nothing_written(workflow_dir.path()));

    let target_dir = workspace_without_origin(1);
    let args = with_targets(&["x86_64-unknown-linux-gnu"]);
    let error = run_init(target_dir.path(), args, false, vec![], false)
        .result
        .unwrap_err();
    assert!(
        matches!(&error, CliError::InitFlagRequiresOrigin { flag, .. } if *flag == "artifact-target"),
        "{error}"
    );
    assert!(nothing_written(target_dir.path()));
}

// Flags produce the interactive run's config and preview, without prompting.
#[test]
fn non_interactive_matches_interactive() {
    let interactive_dir = workspace(1);
    let interactive = run_init(
        interactive_dir.path(),
        InitArgs::default(),
        true,
        vec![
            Answer::Select(1),
            Answer::Confirm(true),
            Answer::Input("x86_64-unknown-linux-gnu"),
            Answer::Confirm(false),
            Answer::Confirm(true),
        ],
        false,
    );
    assert_eq!(interactive.result.unwrap(), std::process::ExitCode::SUCCESS);
    let flags_dir = workspace(1);
    let flags = run_init(
        flags_dir.path(),
        InitArgs {
            versioning: Some(InitVersioning::Fixed),
            no_workflow: true,
            ..with_targets(&["x86_64-unknown-linux-gnu"])
        },
        false,
        vec![],
        false,
    );
    assert_eq!(flags.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert!(flags.prompter.asked.is_empty());
    assert_eq!(config(interactive_dir.path()), config(flags_dir.path()));
    let preview = |out: &str| {
        let start = out.find("First release preview").unwrap();
        let end = out.find("Initialized").unwrap();
        let text = out[start..end].to_owned();
        text.replace(interactive_dir.path().to_str().unwrap(), "")
    };
    assert_eq!(preview(&interactive.out), preview(&flags.out));
}

// A repository with no commit gets the config and a note instead of a preview.
#[test]
fn no_commits_skips_the_preview_and_still_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    callisto_fixtures::git::init_repo(root);
    git(root, &["remote", "add", "origin", "https://github.com/example/app.git"]);
    let run = run_init(root, yes(InitVersioning::Independent), false, vec![], false);
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(run.out.contains(NO_COMMITS), "{}", run.out);
    assert!(!run.out.contains("First release preview"), "{}", run.out);
    assert_eq!(config(root), "# callisto configuration\n");
    assert!(root.join(".changeset/README.md").exists());
}

// --dry-run detects, asks, and previews, then writes nothing.
#[test]
fn dry_run_previews_and_writes_nothing() {
    let dir = workspace(0);
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Confirm(false)],
        true,
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert_eq!(run.prompter.prompts(), [WORKFLOW_PROMPT]);
    assert!(run.out.contains("Release plan"), "{}", run.out);
    assert!(run.out.contains("[DRY-RUN]"));
    assert!(nothing_written(dir.path()));
}

// --dry-run --workflow lists every file it would write: config, changeset README and workflow.
#[test]
fn dry_run_with_workflow_lists_every_file() {
    let dir = workspace(0);
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let out = Shared::default();
    let err = Shared::default();
    assert_eq!(
        run(
            args,
            &global(dir.path(), OutputFormat::Json, true),
            None,
            &mut Scripted::new(vec![], &out),
            &mut out.clone(),
            &mut err.clone(),
            &fake_ls_remote(env!("CARGO_PKG_VERSION")),
        )
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );
    let report: serde_json::Value = serde_json::from_str(&out.text()).unwrap();
    let files: Vec<&str> = report["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file.as_str().unwrap())
        .collect();
    assert!(files.iter().any(|file| file.ends_with("callisto.toml")), "{files:?}");
    assert!(
        files.iter().any(|file| file.ends_with(".changeset/README.md")),
        "{files:?}"
    );
    assert!(
        files.iter().any(|file| file.ends_with("callisto-release.yml")),
        "{files:?}"
    );
    assert!(nothing_written(dir.path()));
}

// JSON keeps stdout for the report; facts and preview go to stderr.
#[test]
fn json_reports_on_stdout() {
    let dir = workspace(0);
    let out = Shared::default();
    let err = Shared::default();
    assert_eq!(
        run(
            yes(InitVersioning::Independent),
            &global(dir.path(), OutputFormat::Json, false),
            None,
            &mut Scripted::new(vec![], &out),
            &mut out.clone(),
            &mut err.clone(),
            &FixtureCliRunner,
        )
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );
    let report: serde_json::Value = serde_json::from_str(&out.text()).unwrap();
    assert_eq!(report["initialized"], true);
    assert_eq!(report["config"], "# callisto configuration\n");
    assert!(err.text().contains("Detected"));
}

fn workflow_file(root: &Path) -> String {
    std::fs::read_to_string(root.join(".github/workflows/callisto-release.yml")).unwrap()
}

/// The real `CliCommandRunner`, whose children ignore the machine's git config as fixture git does. Every call goes
/// through its environment-setting entry point, so caller timeouts become the local git deadline and stderr echoes;
/// piped input, which that runner cannot combine with extra variables, goes to the fixture git runner.
struct FixtureCliRunner;

impl CommandRunner for FixtureCliRunner {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        self.run_with_env(program, args, cwd, &[])
    }
    fn run_with_timeout(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _timeout: std::time::Duration,
    ) -> Result<CommandOutput, CommandError> {
        self.run_with_env(program, args, cwd, &[])
    }
    fn run_quiet(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _timeout: std::time::Duration,
    ) -> Result<CommandOutput, CommandError> {
        self.run_with_env(program, args, cwd, &[])
    }
    fn run_with_env(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        env: &[(&str, &str)],
    ) -> Result<CommandOutput, CommandError> {
        let env: Vec<(&str, &str)> = callisto_fixtures::git::MACHINE_GIT_CONFIG_OFF
            .into_iter()
            .chain(env.iter().copied())
            .collect();
        CliCommandRunner.run_with_env(program, args, cwd, &env)
    }
    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        callisto_fixtures::git::GitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

/// Delegates every call to [`FixtureCliRunner`], except `git
/// ls-remote` (used only to resolve `callisto@<version>`'s commit),
/// answered from canned output -- keeps these tests network-free without
/// faking the many other git calls `run()` legitimately makes against
/// each test's own temp repository.
struct FakeLsRemote {
    stdout: &'static str,
}

impl CommandRunner for FakeLsRemote {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        FixtureCliRunner.run(program, args, cwd)
    }
    fn run_with_timeout(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: std::time::Duration,
    ) -> Result<CommandOutput, CommandError> {
        FixtureCliRunner.run_with_timeout(program, args, cwd, timeout)
    }
    fn run_quiet(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: std::time::Duration,
    ) -> Result<CommandOutput, CommandError> {
        if program == "git" && args.first() == Some(&"ls-remote") {
            return Ok(CommandOutput {
                exit_code: Some(0),
                stdout: self.stdout.to_owned(),
                stderr: String::new(),
            });
        }
        FixtureCliRunner.run_quiet(program, args, cwd, timeout)
    }
    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        FixtureCliRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

const FAKE_COMMIT: &str = "cccccccccccccccccccccccccccccccccccccccc";

fn fake_ls_remote(version: &str) -> FakeLsRemote {
    FakeLsRemote {
        stdout: Box::leak(
            format!("{FAKE_COMMIT}\trefs/tags/callisto@{version}\n{FAKE_COMMIT}\trefs/tags/callisto@{version}^{{}}\n")
                .into_boxed_str(),
        ),
    }
}

// Answering yes to the interactive question writes the generated workflow.
#[test]
fn interactive_workflow_confirm_writes_the_generated_file() {
    let dir = workspace(0);
    let run = run_init_with_runner(
        dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Confirm(true), Answer::Confirm(true)],
        false,
        &fake_ls_remote(env!("CARGO_PKG_VERSION")),
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert_eq!(run.prompter.prompts(), [WORKFLOW_PROMPT, WRITE_PROMPT]);
    assert_eq!(run.prompter.asked[0].1.as_deref(), Some("true"), "defaults to Y");
    let workflow = workflow_file(dir.path());
    assert!(
        workflow.contains(&format!(
            "uses: orin-dx/callisto/.github/actions/callisto-action@{FAKE_COMMIT} # v{}",
            env!("CARGO_PKG_VERSION")
        )),
        "{workflow}"
    );
    assert!(workflow.contains("with: {mode: version-pr, branch: \"main\"}"));
    assert!(workflow.contains("mode: execute"));
    assert!(
        run.out.contains(".github/workflows/callisto-release.yml:"),
        "{}",
        run.out
    );
}

// `--workflow` generates without asking, even non-interactively.
#[test]
fn workflow_flag_generates_without_asking() {
    let dir = workspace(0);
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    assert_eq!(
        run_init_with_runner(
            dir.path(),
            args,
            false,
            vec![],
            false,
            &fake_ls_remote(env!("CARGO_PKG_VERSION")),
        )
        .result
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );
    assert!(dir.path().join(".github/workflows/callisto-release.yml").exists());
}

// Writing a workflow prints that a merge to the default branch publishes, and records it
// as an info diagnostic; a dry run writes nothing and says nothing.
#[test]
fn written_workflow_notes_that_merging_publishes() {
    let note = "Merging to `main` publishes: require pull requests and reviews on `main` (GitHub → Settings → Rules).";
    let args = || InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let text = workspace(0);
    let run = run_init_with_runner(
        text.path(),
        args(),
        false,
        vec![],
        false,
        &fake_ls_remote(env!("CARGO_PKG_VERSION")),
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert_eq!(run.err.matches(note).count(), 1, "{}", run.err);
    assert!(!run.out.contains(note), "{}", run.out);
    assert!(
        run.out.contains(".github/workflows/callisto-release.yml: ") && !run.out.contains("\njobs:"),
        "the path and a summary, not the file: {}",
        run.out
    );

    let dir = workspace(0);
    let out = Shared::default();
    let err = Shared::default();
    run_with_json(dir.path(), args(), false, &out, &err);
    let report: serde_json::Value = serde_json::from_str(&out.text()).unwrap();
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    assert_eq!(diagnostics[0]["code"], "workflow-merge-publishes");
    assert_eq!(diagnostics[0]["severity"], "info");
    assert_eq!(diagnostics[0]["message"], note);

    let dry = workspace(0);
    let out = Shared::default();
    let err = Shared::default();
    run_with_json(dry.path(), args(), true, &out, &err);
    assert!(!err.text().contains("Merging to"), "{}", err.text());
    let report: serde_json::Value = serde_json::from_str(&out.text()).unwrap();
    assert!(
        report
            .get("diagnostics")
            .is_none_or(|d| d.as_array().unwrap().is_empty()),
        "{report}"
    );
}

/// `@changesets/cli` 2.x's `changeset init` output with `fixed` filled in, in a workspace of `@acme/{cli,core}`.
const CHANGESETS_V2: &str = r#"{
  "$schema": "https://unpkg.com/@changesets/config@2.3.1/schema.json",
  "changelog": "@changesets/cli/changelog",
  "commit": false,
  "fixed": [["@acme/*"]],
  "linked": [],
  "access": "restricted",
  "baseBranch": "release",
  "updateInternalDependencies": "patch",
  "ignore": []
}"#;

fn npm_workspace_with_changesets(config: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (path, content) in [
        ("package.json", r#"{"private":true,"workspaces":["packages/*"]}"#),
        ("packages/cli/package.json", r#"{"name":"@acme/cli","version":"1.0.0"}"#),
        (
            "packages/core/package.json",
            r#"{"name":"@acme/core","version":"1.0.0"}"#,
        ),
        (".changeset/config.json", config),
    ] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), content).unwrap();
    }
    callisto_fixtures::git::init_repo(root);
    git(
        root,
        &["remote", "add", "origin", "https://github.com/example/tools.git"],
    );
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "fixture"]);
    dir
}

fn report_diagnostics(out: &Shared) -> Vec<serde_json::Value> {
    let report: serde_json::Value = serde_json::from_str(&out.text()).unwrap();
    report["diagnostics"].as_array().cloned().unwrap_or_default()
}

// A real v2 config carries `fixed` into `[[fixed-group]]`, and with `--yes` accepting the public publish, reports
// the access hazard and every other key it dropped.
#[test]
fn a_changesets_v2_config_becomes_fixed_groups_and_reports_what_it_drops() {
    let dir = npm_workspace_with_changesets(CHANGESETS_V2);
    let (out, err) = (Shared::default(), Shared::default());
    let args = InitArgs {
        no_workflow: true,
        ..yes(InitVersioning::Independent)
    };
    run_with_json(dir.path(), args, false, &out, &err);

    let written = config(dir.path());
    assert!(
        written.contains("[[fixed-group]]\nname = \"fixed-1\"\nmembers = [\"npm/@acme/cli\", \"npm/@acme/core\"]"),
        "{written}"
    );

    let diagnostics = report_diagnostics(&out);
    assert!(diagnostics
        .iter()
        .all(|d| d["code"] == "changesets-config-key-dropped" && d["severity"] == "warning"));
    let messages: Vec<&str> = diagnostics.iter().map(|d| d["message"].as_str().unwrap()).collect();
    for (key, word) in [
        ("`fixed`", "add packages created later by hand"),
        ("`access`", "npm/@acme/cli, npm/@acme/core"),
        ("`baseBranch`", "no workflow was generated"),
    ] {
        let found: Vec<&&str> = messages.iter().filter(|m| m.contains(key)).collect();
        assert!(found.len() == 1 && found[0].contains(word), "{key}: {messages:?}");
    }
}

// The access hazard refuses before any prompt or write; the error names each package.
#[test]
fn restricted_access_refuses_without_yes_naming_each_public_package() {
    let dir = npm_workspace_with_changesets(CHANGESETS_V2);
    let args = InitArgs {
        versioning: Some(InitVersioning::Independent),
        no_workflow: true,
        ..Default::default()
    };
    let run = run_init(dir.path(), args, true, vec![], false);
    let error = run.result.unwrap_err();
    assert!(
        matches!(&error, CliError::InitChangesetsAccess { packages } if packages == &["npm/@acme/cli", "npm/@acme/core"]),
        "{error}"
    );
    assert!(miette::Diagnostic::help(&error)
        .unwrap()
        .to_string()
        .contains("publishConfig.access"));
    assert_eq!(miette::Diagnostic::code(&error).unwrap().to_string(), "E342");
    // The refusal names the hazard; its own warning would only repeat it, while the other findings are not lost.
    assert!(!run.err.contains("restricted or absent"), "{}", run.err);
    assert_eq!(run.err.matches("`changelog` is not honoured").count(), 1, "{}", run.err);
    assert!(run.prompter.prompts().is_empty());
    assert!(!dir.path().join("callisto.toml").exists());
}

// A dry run writes nothing, so it previews with the warning instead of refusing.
#[test]
fn a_dry_run_reports_the_access_hazard_instead_of_refusing() {
    let dir = npm_workspace_with_changesets(CHANGESETS_V2);
    let args = InitArgs {
        versioning: Some(InitVersioning::Independent),
        no_workflow: true,
        ..Default::default()
    };
    let run = run_init(dir.path(), args, true, vec![], true);
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(run.err.contains("npm/@acme/cli, npm/@acme/core"), "{}", run.err);
    assert!(!dir.path().join("callisto.toml").exists());
}

// `baseBranch` is the workflow's branch filter, for a fresh init and for a later `--workflow` alike.
#[test]
fn base_branch_sets_the_generated_workflow_branch_filter() {
    let dir = npm_workspace_with_changesets(&CHANGESETS_V2.replace("restricted", "public"));
    let (out, err) = (Shared::default(), Shared::default());
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    assert_eq!(
        run(
            args,
            &global(dir.path(), OutputFormat::Json, false),
            None,
            &mut Scripted::new(vec![], &out),
            &mut out.clone(),
            &mut err.clone(),
            &fake_ls_remote(env!("CARGO_PKG_VERSION")),
        )
        .unwrap(),
        ExitCode::SUCCESS
    );
    assert!(
        workflow_file(dir.path()).contains(r#"branches: ["release"]"#),
        "{}",
        workflow_file(dir.path())
    );
    assert!(
        err.text()
            .contains("default branch: release (from `baseBranch` in .changeset/config.json)"),
        "{}",
        err.text()
    );
    assert!(err.text().contains("on each push to `release`"), "{}", err.text());
    assert!(!report_diagnostics(&out)
        .iter()
        .any(|d| d["message"].as_str().unwrap().contains("`baseBranch`")));

    std::fs::remove_file(scaffold::workflow_path(dir.path())).unwrap();
    let retry = InitArgs {
        workflow: true,
        ..Default::default()
    };
    let run = run_init_with_runner(
        dir.path(),
        retry,
        false,
        vec![],
        false,
        &fake_ls_remote(env!("CARGO_PKG_VERSION")),
    );
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert!(workflow_file(dir.path()).contains(r#"branches: ["release"]"#));
}

// `--yes` never prompts, whether or not stdin is a terminal, even when several packages could be asked about.
#[test]
fn yes_asks_nothing_for_several_packages_in_any_terminal_state() {
    for interactive in [true, false] {
        let dir = npm_workspace_with_changesets(&CHANGESETS_V2.replace("restricted", "public"));
        let args = InitArgs {
            yes: true,
            no_workflow: true,
            ..Default::default()
        };
        let run = run_init(dir.path(), args, interactive, vec![], false);
        assert_eq!(run.result.unwrap(), ExitCode::SUCCESS, "interactive: {interactive}");
        assert!(run.prompter.prompts().is_empty(), "interactive: {interactive}");
    }
}

// A workflow that cannot be built does not hide the `baseBranch` it would have used.
#[test]
fn base_branch_is_reported_when_the_default_workflow_cannot_be_built() {
    let dir = npm_workspace_with_changesets(&CHANGESETS_V2.replace("restricted", "public"));
    std::fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
    std::fs::write(
        dir.path().join(".github/workflows/callisto-release.yml"),
        "name: mine\n",
    )
    .unwrap();
    let (out, err) = (Shared::default(), Shared::default());
    run_with_json(dir.path(), yes(InitVersioning::Independent), false, &out, &err);
    assert!(report_diagnostics(&out).iter().any(|d| d["message"]
        .as_str()
        .unwrap()
        .contains("Keeping the existing GitHub Actions workflow")));
    assert_eq!(
        err.text()
            .matches("Keeping the existing GitHub Actions workflow")
            .count(),
        1,
        "{}",
        err.text()
    );
    assert!(report_diagnostics(&out)
        .iter()
        .any(|d| d["message"].as_str().unwrap().contains("no workflow was generated")));
}

// A `fixed` group that names no npm package writes nothing and is reported.
#[test]
fn fixed_groups_naming_no_npm_package_are_reported_not_written() {
    let dir = workspace(0);
    std::fs::create_dir_all(dir.path().join(".changeset")).unwrap();
    std::fs::write(
        dir.path().join(".changeset/config.json"),
        r#"{"fixed": [["core"]], "linked": [["core"]]}"#,
    )
    .unwrap();
    let (out, err) = (Shared::default(), Shared::default());
    let args = InitArgs {
        no_workflow: true,
        ..yes(InitVersioning::Independent)
    };
    run_with_json(dir.path(), args, false, &out, &err);
    let diagnostics = report_diagnostics(&out);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(diagnostics
        .iter()
        .any(|d| d["message"].as_str().unwrap().contains("No npm package matches `core`")));
    assert!(diagnostics
        .iter()
        .any(|d| d["message"].as_str().unwrap().contains("`linked` is not translated")));
    assert!(!config(dir.path()).contains("fixed-group"));
}

fn run_with_json(root: &Path, args: InitArgs, dry_run: bool, out: &Shared, err: &Shared) {
    assert_eq!(
        run(
            args,
            &global(root, OutputFormat::Json, dry_run),
            None,
            &mut Scripted::new(vec![], out),
            &mut out.clone(),
            &mut err.clone(),
            &fake_ls_remote(env!("CARGO_PKG_VERSION")),
        )
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );
}

// An unresolvable tag (offline, or an unreleased version) errors clearly, naming the fix.
#[test]
fn unresolvable_version_errors_naming_the_fix() {
    let dir = workspace(0);
    let empty = FakeLsRemote { stdout: "" };
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let run = run_init_with_runner(dir.path(), args, false, vec![], false, &empty);
    let error = run.result.unwrap_err();
    assert!(
        matches!(
            &error,
            CliError::Graph(GraphError::InitWorkflowVersionUnresolved { .. })
        ),
        "{error}"
    );
    assert!(error.to_string().contains("couldn't resolve"), "{error}");
    assert!(error.to_string().contains(env!("CARGO_PKG_VERSION")), "{error}");
    assert!(!dir.path().join(".github/workflows/callisto-release.yml").exists());
}

// Declining interactively and `--no-workflow` write no workflow.
#[test]
fn workflow_declined_or_disabled_writes_nothing() {
    let declined = workspace(0);
    let run = run_init(
        declined.path(),
        InitArgs::default(),
        true,
        vec![Answer::Confirm(false), Answer::Confirm(true)],
        false,
    );
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert!(!declined.path().join(".github/workflows/callisto-release.yml").exists());

    let no_flag = workspace(0);
    let args = InitArgs {
        no_workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let run = run_init(no_flag.path(), args, false, vec![], false);
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    assert!(run.prompter.prompts().is_empty());
    assert!(!no_flag.path().join(".github/workflows/callisto-release.yml").exists());
}

// An existing workflow file errors before the preview, in both normal and --dry-run runs.
#[test]
fn existing_workflow_file_errors_before_the_preview_and_writes_nothing() {
    for dry_run in [false, true] {
        let dir = workspace(0);
        std::fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
        std::fs::write(dir.path().join(".github/workflows/callisto-release.yml"), "mine\n").unwrap();
        let args = InitArgs {
            workflow: true,
            ..yes(InitVersioning::Independent)
        };
        let run = run_init(dir.path(), args, false, vec![], dry_run);
        let error = run.result.unwrap_err();
        assert!(
            matches!(&error, CliError::Graph(GraphError::InitWorkflowExists { .. })),
            "{error}"
        );
        assert!(error.to_string().contains("release.yml"), "{error}");
        assert!(!run.out.contains("First release preview"), "{}", run.out);
        assert!(!run.out.contains("callisto.toml:"), "{}", run.out);
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".github/workflows/callisto-release.yml")).unwrap(),
            "mine\n"
        );
        assert!(!dir.path().join("callisto.toml").exists());
    }
}

// The two flags are mutually exclusive; the question is never asked.
#[test]
fn workflow_and_no_workflow_together_error_without_asking() {
    let dir = workspace(0);
    let args = InitArgs {
        workflow: true,
        no_workflow: true,
        ..InitArgs::default()
    };
    let run = run_init(dir.path(), args, true, vec![], false);
    let error = run.result.unwrap_err();
    assert!(matches!(&error, CliError::InitWorkflowFlagsConflict), "{error}");
    assert!(run.prompter.prompts().is_empty());
    assert!(nothing_written(dir.path()));
}

/// An npm package with an attached platform package but no `napi.targets`.
fn platform_workspace_without_napi_targets() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (path, content) in [
        (
            "package.json",
            r#"{"name":"root","version":"0.0.0","private":true,"workspaces":["web","web-linux-x64-gnu"]}"#,
        ),
        (
            "web/package.json",
            r#"{"name":"web","version":"1.0.0","optionalDependencies":{"web-linux-x64-gnu":"1.0.0"}}"#,
        ),
        (
            "web-linux-x64-gnu/package.json",
            r#"{"name":"web-linux-x64-gnu","version":"1.0.0","os":["linux"],"cpu":["x64"]}"#,
        ),
    ] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), content).unwrap();
    }
    callisto_fixtures::git::init_repo(root);
    git(
        root,
        &["remote", "add", "origin", "https://github.com/example/tools.git"],
    );
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "fixture"]);
    dir
}

// Shipping binaries generates plan -> build -> execute.
#[test]
fn shipping_binaries_generates_the_build_matrix_workflow() {
    let dir = workspace(1);
    let args = InitArgs {
        workflow: true,
        ..with_targets(&["x86_64-unknown-linux-gnu"])
    };
    assert_eq!(
        run_init_with_runner(
            dir.path(),
            args,
            false,
            vec![],
            false,
            &fake_ls_remote(env!("CARGO_PKG_VERSION")),
        )
        .result
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );
    let workflow = workflow_file(dir.path());
    for expected in [
        "callisto release plan --from-release-commit",
        "include: ${{ fromJSON(needs.plan.outputs.matrix) }}",
        "callisto release execute",
        "with: {mode: version-pr, branch: \"main\"}",
    ] {
        assert!(workflow.contains(expected), "`{expected}` missing:\n{workflow}");
    }
}

// A shape no generated workflow covers skips the question with a note that
// also lands in InitReport.diagnostics for a --format json caller.
#[test]
fn unsupported_workspace_skips_workflow_generation_with_a_json_diagnostic() {
    let dir = platform_workspace_without_napi_targets();
    let out = Shared::default();
    let err = Shared::default();
    assert_eq!(
        run(
            InitArgs::default(),
            &global(dir.path(), OutputFormat::Json, false),
            Some(crate::tty::Prompts::for_tests()),
            &mut Scripted::new(vec![Answer::Confirm(true)], &out),
            &mut out.clone(),
            &mut err.clone(),
            &FixtureCliRunner,
        )
        .unwrap(),
        std::process::ExitCode::SUCCESS
    );
    let report: serde_json::Value = serde_json::from_str(&out.text()).unwrap();
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{report}");
    assert_eq!(diagnostics[0]["code"], "workflow-generation-unsupported");
    assert_eq!(diagnostics[0]["severity"], "warning");
    assert!(
        diagnostics[0]["message"].as_str().unwrap().contains("napi.targets"),
        "{report}"
    );
    assert!(!dir.path().join(".github/workflows/callisto-release.yml").exists());
}

// Passing --workflow for a shape no generated workflow covers errors, naming why.
#[test]
fn explicit_workflow_flag_errors_for_an_unsupported_workspace() {
    let dir = platform_workspace_without_napi_targets();
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let run = run_init(dir.path(), args, false, vec![], false);
    let error = run.result.unwrap_err();
    assert!(
        matches!(&error, CliError::Graph(GraphError::InitWorkflowUnsupported { .. })),
        "{error}"
    );
    assert!(error.to_string().contains("napi.targets"), "{error}");
    assert!(nothing_written(dir.path()));
}

// Answers feed `callisto.toml`, which a workflow-only run leaves alone, so they are refused instead of dropped.
#[test]
fn workflow_retry_refuses_flags_it_would_drop() {
    let dir = workspace(0);
    std::fs::write(dir.path().join("callisto.toml"), "# existing\n").unwrap();
    let dropped = [
        InitArgs {
            versioning: Some(InitVersioning::Fixed),
            ..Default::default()
        },
        InitArgs {
            artifact_targets: vec!["x86_64-unknown-linux-gnu".to_owned()],
            ..Default::default()
        },
    ];
    for args in dropped {
        let args = InitArgs { workflow: true, ..args };
        let error = run_init(dir.path(), args, false, vec![], false).result.unwrap_err();
        assert!(
            matches!(error, CliError::Graph(GraphError::InitAlreadyInitialized { .. })),
            "{error}"
        );
    }
}

// A real workflow-only write is reported as a write, and --dry-run writes nothing.
#[test]
fn workflow_retry_reports_a_write_and_honours_dry_run() {
    let dir = workspace(0);
    std::fs::write(dir.path().join("callisto.toml"), "# existing\n").unwrap();
    let retry = || InitArgs {
        workflow: true,
        ..Default::default()
    };
    let version = env!("CARGO_PKG_VERSION");
    let dry = run_init_with_runner(dir.path(), retry(), false, vec![], true, &fake_ls_remote(version));
    assert_eq!(dry.result.unwrap(), ExitCode::SUCCESS);
    assert!(dry.out.contains("[DRY-RUN]"), "{}", dry.out);
    assert!(!dir.path().join(".github/workflows/callisto-release.yml").exists());

    let real = run_init_with_runner(dir.path(), retry(), false, vec![], false, &fake_ls_remote(version));
    assert_eq!(real.result.unwrap(), ExitCode::SUCCESS);
    assert!(!real.out.contains("[DRY-RUN]"), "{}", real.out);
    assert!(dir.path().join(".github/workflows/callisto-release.yml").exists());
}

// A non-hosted origin reads like no origin: init never pushes, so it still previews the first release.
#[test]
fn init_previews_with_a_file_url_or_local_path_origin() {
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare"]);
    let path = remote.path().to_str().unwrap().to_owned();
    for url in [format!("file://{path}"), path] {
        let dir = workspace_without_origin(1);
        git(dir.path(), &["remote", "add", "origin", &url]);
        let run = run_init(dir.path(), yes(InitVersioning::Independent), false, vec![], false);
        assert_eq!(
            run.result.unwrap(),
            std::process::ExitCode::SUCCESS,
            "{url}: {}",
            run.err
        );
        assert!(run.out.contains("First release preview"), "{url}: {}", run.out);
    }
}

// A configured but non-hosted origin gets its own wording on the flag error and in the detected facts.
#[test]
fn a_flag_that_needs_a_hosted_origin_says_when_origin_is_not_hosted() {
    let dir = workspace_without_origin(1);
    git(dir.path(), &["remote", "add", "origin", "/srv/vcs/team-repo.git"]);
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let run = run_init(dir.path(), args, false, vec![], false);
    let error = run.result.unwrap_err();
    assert!(
        matches!(
            &error,
            CliError::InitFlagRequiresOrigin {
                not_hosted: Some(_),
                ..
            }
        ),
        "{error}"
    );
    assert!(error.to_string().contains("is not hosted"), "{error}");
    assert!(run.out.contains("origin: not hosted"), "{}", run.out);
    assert!(!format!("{error:?}{}", run.out).contains("team-repo"));
    assert!(nothing_written(dir.path()));
}

// Notes queued before the write question are said once whether the write is confirmed or declined.
#[test]
fn interactive_notes_are_said_once_on_confirm_and_kept_on_decline() {
    for (confirm, written) in [(true, true), (false, false)] {
        let dir = workspace_without_origin(1);
        let run = run_init(
            dir.path(),
            InitArgs::default(),
            true,
            vec![Answer::Select(0), Answer::Confirm(confirm)],
            false,
        );
        assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
        assert_eq!(
            run.err.matches("No `origin` remote").count(),
            1,
            "{confirm}: {}",
            run.err
        );
        assert_eq!(dir.path().join("callisto.toml").exists(), written, "{confirm}");
    }
}

// A declined write says each queued note once on stderr before the question, then that nothing was written.
#[test]
fn a_declined_write_says_each_note_once_and_writes_nothing() {
    let dir = workspace_without_origin(1);
    let out = Shared::default();
    let err = Shared::default();
    let code = run(
        InitArgs::default(),
        &global(dir.path(), OutputFormat::Text, false),
        Some(crate::tty::Prompts::for_tests()),
        &mut Scripted::new(vec![Answer::Select(0), Answer::Confirm(false)], &out),
        &mut out.clone(),
        &mut err.clone(),
        &CliCommandRunner,
    )
    .unwrap();
    assert_eq!(code, std::process::ExitCode::SUCCESS);
    assert_eq!(err.text().matches("No `origin` remote").count(), 1, "{}", err.text());
    assert!(!out.text().contains("No `origin` remote"), "{}", out.text());
    assert_eq!(out.text().matches(crate::tty::CANCELLED).count(), 1, "{}", out.text());
    assert!(!dir.path().join("callisto.toml").exists());
    assert!(!dir.path().join(".changeset/README.md").exists());
}

// A pending-work check that fails is named on stderr once; init still succeeds.
#[test]
fn a_failed_pending_work_check_is_named_in_the_preview() {
    let dir = workspace(0);
    std::fs::create_dir_all(dir.path().join(".changeset")).unwrap();
    std::fs::write(
        dir.path().join(".changeset/broken.md"),
        "---\n\"cargo/core\": nonsense\n---\n\nText.\n",
    )
    .unwrap();
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "broken changeset"]);
    let args = InitArgs {
        yes: true,
        no_workflow: true,
        ..Default::default()
    };
    let (out, err) = (Shared::default(), Shared::default());
    run_with_json(dir.path(), args, false, &out, &err);
    let note = "could not check for pending version work (E";
    assert_eq!(err.text().matches(note).count(), 1, "{}", err.text());
    // The pending-work code means work was found, so a failed check stays out of the report.
    let listed = report_diagnostics(&out)
        .iter()
        .filter(|d| d["message"].as_str().is_some_and(|m| m.contains(note)))
        .count();
    assert_eq!(listed, 0, "{}", out.text());
}

// In text mode the merge note and its advice come before the next steps.
#[test]
fn the_merge_note_precedes_the_next_steps() {
    let dir = workspace(0);
    let combined = Shared::default();
    let args = InitArgs {
        workflow: true,
        ..yes(InitVersioning::Independent)
    };
    let code = run(
        args,
        &global(dir.path(), OutputFormat::Text, false),
        None,
        &mut Scripted::new(vec![], &combined),
        &mut combined.clone(),
        &mut combined.clone(),
        &fake_ls_remote(env!("CARGO_PKG_VERSION")),
    )
    .unwrap();
    assert_eq!(code, ExitCode::SUCCESS);
    let text = combined.text();
    let merge = text
        .find("Merging to `main` publishes: require pull requests")
        .expect(&text);
    let next = text.find("Next steps").expect(&text);
    assert!(merge < next, "{text}");
    assert_eq!(text.matches("Merging to `main` publishes").count(), 1, "{text}");
}

// A skipped-workflow warning is queued before the preview runs; a release the preview says would fail must not
// swallow it, and does not stop init writing the config.
#[test]
fn a_skipped_workflow_warning_prints_once_beside_a_preview_error() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("package.json"),
        "{\"name\":\"solo\",\"version\":\"1.0.0\",\"packageManager\":\"yarn@4.0.0\"}\n",
    )
    .unwrap();
    std::fs::write(root.join("yarn.lock"), "").unwrap();
    std::fs::write(
        root.join(".yarnrc.yml"),
        "npmRegistryServer: \"https://npm.example.test\"\n",
    )
    .unwrap();
    callisto_fixtures::git::init_repo(root);
    git(
        root,
        &["remote", "add", "origin", "https://github.com/example/tools.git"],
    );
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "fixture"]);
    let args = InitArgs {
        yes: true,
        ..Default::default()
    };
    let run = run_init_with_runner(root, args, false, vec![], false, &FakeLsRemote { stdout: "" });
    assert_eq!(run.result.unwrap(), std::process::ExitCode::SUCCESS);
    let failure = run
        .out
        .lines()
        .find(|line| line.starts_with("This release would fail:"));
    assert!(
        failure.is_some_and(|line| line.contains("npmRegistryServer")),
        "{}",
        run.out
    );
    assert_eq!(
        run.err.matches("Skipping the GitHub Actions workflow").count(),
        1,
        "{}",
        run.err
    );
    // The diagnostics list, and so the JSON report, carries it too.
    assert!(run.err.contains("warning: This release would fail:"), "{}", run.err);
}

#[test]
fn flag_only_mistakes_fail_before_any_question() {
    let triple = "x86_64-unknown-linux-gnu";
    let cases: [(InitArgs, &str); 2] = [
        (
            InitArgs {
                artifact_targets: vec![triple.to_owned(), triple.to_owned()],
                ..Default::default()
            },
            "`x86_64-unknown-linux-gnu`",
        ),
        (
            InitArgs {
                artifact_targets: vec![triple.to_owned()],
                product_package: Some("cargo/nope".to_owned()),
                ..Default::default()
            },
            "nope",
        ),
    ];
    for (args, named) in cases {
        let dir = workspace(1);
        let run = run_init(dir.path(), args, true, vec![], false);
        let error = run.result.unwrap_err();
        assert!(error.to_string().contains(named), "{error}");
        assert!(run.prompter.asked.is_empty(), "asked {:?}", run.prompter.prompts());
        assert!(nothing_written(dir.path()));
    }
}

/// Only an existing workflow skips the question: a workflow path that cannot be checked (a symlink loop) is still
/// offered, and accepting it surfaces the error before anything is written.
#[cfg(unix)]
#[test]
fn a_workflow_path_that_cannot_be_checked_is_still_offered_and_fails_before_writing() {
    let dir = workspace(0);
    let workflow = scaffold::workflow_path(dir.path());
    std::fs::create_dir_all(workflow.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&workflow, &workflow).unwrap();
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Confirm(true), Answer::Confirm(true)],
        false,
    );
    assert!(run.result.is_err(), "{}", run.out);
    assert_eq!(run.prompter.prompts().first().copied(), Some(WORKFLOW_PROMPT));
    assert!(!dir.path().join("callisto.toml").exists());
}

#[test]
fn an_existing_workflow_is_not_offered_and_is_skipped_with_the_note_yes_prints() {
    let dir = workspace(0);
    let workflow = scaffold::workflow_path(dir.path());
    std::fs::create_dir_all(workflow.parent().unwrap()).unwrap();
    std::fs::write(&workflow, "name: mine\n").unwrap();
    let run = run_init(
        dir.path(),
        InitArgs::default(),
        true,
        vec![Answer::Confirm(true)],
        false,
    );
    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS);
    assert_eq!(run.prompter.prompts(), [WRITE_PROMPT]);
    assert_eq!(
        run.err.matches("Keeping the existing GitHub Actions workflow").count(),
        1,
        "{}",
        run.err
    );
    assert!(!run.out.contains("Keeping the existing"), "{}", run.out);
    // Retrying as-is would hit the same file, so the note only says how to regenerate it.
    assert!(!run.err.contains("to retry"), "{}", run.err);
    assert_eq!(std::fs::read_to_string(&workflow).unwrap(), "name: mine\n");
}

/// The product question resolves a typed name against the whole workspace, not only the listed binaries.
#[test]
fn a_typed_product_name_resolves_against_the_whole_workspace() {
    let dir = workspace(2);
    let root = dir.path();
    // npm libraries: `app` shares a binary's bare name, `1` and `2` look like row numbers.
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"js","private":true,"workspaces":["js/*"]}"#,
    )
    .unwrap();
    for name in ["app", "1"] {
        std::fs::create_dir_all(root.join("js").join(name)).unwrap();
        std::fs::write(
            root.join("js").join(name).join("package.json"),
            format!(r#"{{"name":"{name}","version":"1.0.0"}}"#),
        )
        .unwrap();
    }
    let facts = scaffold::detect(root, &IgnoreWalkLocator::new(root), &FixtureCliRunner).unwrap();
    let binaries: Vec<&InitPackage> = facts.binary_packages().collect();
    let ids: Vec<&str> = binaries.iter().map(|package| package.id.as_str()).collect();
    assert_eq!(ids, ["cargo/app", "cargo/tool"]);
    let named = |word| product_named(&facts, &binaries, word);

    assert_eq!(named("tool"), Some(Ok(1)), "a bare name only one package has");
    assert_eq!(named("cargo/app"), Some(Ok(0)), "a qualified id");
    for word in ["app", "1", "core", "npm/app"] {
        let flag = facts.product_package(word).unwrap_err().to_string();
        assert_eq!(
            named(word),
            Some(Err(flag)),
            "{word}: refused for the flag's reason, not taken as a row"
        );
    }
    assert!(named("app").unwrap().unwrap_err().contains("more than one package"));
    assert_eq!(named("2"), None, "a word naming no package may be a row");
    assert_eq!(named("missing"), None);
}

/// Every workflow state against every way the workflow is asked for. A required workflow that cannot be had fails
/// before anything is written; an automatic one that cannot be built is warned about once and `init` goes on; a
/// skipped one is not looked at; a workflow already there is never overwritten; and one that fails to write after
/// `callisto.toml` is recovered by `callisto init --workflow`, as the error says.
#[cfg(unix)]
#[test]
fn workflow_outcomes_for_each_state_and_way_of_asking() {
    use std::os::unix::fs::PermissionsExt as _;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum State {
        Absent,
        Existing,
        Unbuildable,
        Unwritable,
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Asked {
        Required,
        Automatic,
        Skipped,
    }
    let mine = "name: mine\n";
    for state in [State::Absent, State::Existing, State::Unbuildable, State::Unwritable] {
        for asked in [Asked::Required, Asked::Automatic, Asked::Skipped] {
            let label = format!("{state:?}, {asked:?}");
            let dir = workspace(0);
            let root = dir.path();
            let workflow = scaffold::workflow_path(root);
            let workflows = workflow.parent().unwrap().to_path_buf();
            std::fs::create_dir_all(&workflows).unwrap();
            match state {
                State::Existing => std::fs::write(&workflow, mine).unwrap(),
                State::Unwritable => {
                    std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o555)).unwrap()
                }
                State::Absent | State::Unbuildable => {}
            }
            // The action tag the workflow pins is missing, so it cannot be built.
            let version = if state == State::Unbuildable {
                "0.0.0-missing"
            } else {
                env!("CARGO_PKG_VERSION")
            };
            let runner = fake_ls_remote(version);
            let args = match asked {
                Asked::Required => InitArgs {
                    workflow: true,
                    ..yes(InitVersioning::Independent)
                },
                Asked::Automatic => yes(InitVersioning::Independent),
                Asked::Skipped => InitArgs {
                    no_workflow: true,
                    ..yes(InitVersioning::Independent)
                },
            };
            let run = run_init_with_runner(root, args, false, vec![], false, &runner);
            std::fs::set_permissions(&workflows, std::fs::Permissions::from_mode(0o755)).unwrap();
            let config_written = root.join("callisto.toml").exists();
            let warnings = |text: &str| run.err.matches(text).count();
            if state == State::Existing {
                assert_eq!(std::fs::read_to_string(&workflow).unwrap(), mine, "{label}");
            }
            match (state, asked) {
                (_, Asked::Skipped) => {
                    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS, "{label}");
                    assert!(config_written, "{label}");
                    assert_eq!(workflow.exists(), state == State::Existing, "{label}");
                    assert_eq!(warnings("GitHub Actions workflow"), 0, "{label}: {}", run.err);
                }
                (State::Absent, Asked::Required | Asked::Automatic) => {
                    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS, "{label}");
                    assert!(config_written && workflow.exists(), "{label}");
                }
                (State::Existing | State::Unbuildable, Asked::Required) => {
                    assert!(run.result.is_err(), "{label}");
                    assert!(!config_written, "{label}: a required workflow fails before any write");
                    assert!(!root.join(".changeset/README.md").exists(), "{label}");
                }
                (State::Existing, Asked::Automatic) => {
                    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS, "{label}");
                    assert!(config_written, "{label}");
                    assert_eq!(
                        warnings("Keeping the existing GitHub Actions workflow"),
                        1,
                        "{label}: {}",
                        run.err
                    );
                }
                (State::Unbuildable, Asked::Automatic) => {
                    assert_eq!(run.result.unwrap(), ExitCode::SUCCESS, "{label}");
                    assert!(config_written && !workflow.exists(), "{label}");
                    assert_eq!(
                        warnings("Skipping the GitHub Actions workflow"),
                        1,
                        "{label}: {}",
                        run.err
                    );
                }
                (State::Unwritable, Asked::Required | Asked::Automatic) => {
                    let error = run.result.unwrap_err();
                    assert_eq!(
                        miette::Diagnostic::code(&error).map(|code| code.to_string()).as_deref(),
                        Some("E278"),
                        "{label}: {error:?}"
                    );
                    let help = miette::Diagnostic::help(&error)
                        .map(|help| help.to_string())
                        .unwrap_or_default();
                    assert!(help.contains("callisto init --workflow"), "{label}: {help}");
                    assert!(config_written && !workflow.exists(), "{label}");
                    let retry = InitArgs {
                        workflow: true,
                        yes: true,
                        ..Default::default()
                    };
                    let retried = run_init_with_runner(root, retry, false, vec![], false, &runner);
                    assert_eq!(retried.result.unwrap(), ExitCode::SUCCESS, "{label}: {}", retried.err);
                    assert!(workflow.exists(), "{label}");
                }
            }
        }
    }
}

/// A stream that refuses any write containing `needle`.
struct RefusesLine(&'static str);

impl Write for RefusesLine {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if String::from_utf8_lossy(buf).contains(self.0) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The review `init` writes is required, even inside the workflow it is building: a review line that cannot be written
/// fails `init` before anything is written, rather than reading as a workflow that could not be built.
#[test]
fn a_review_line_that_cannot_be_written_fails_before_any_write() {
    for format in [OutputFormat::Text, OutputFormat::Json] {
        let dir = workspace(0);
        let out = Shared::default();
        let refusing = RefusesLine("default branch:");
        let (mut out_stream, mut err_stream): (Box<dyn Write>, Box<dyn Write>) = match format {
            OutputFormat::Json => (Box::new(out.clone()), Box::new(refusing)),
            OutputFormat::Text => (Box::new(refusing), Box::new(out.clone())),
        };
        let result = run(
            yes(InitVersioning::Independent),
            &global(dir.path(), format, false),
            None,
            &mut Scripted::new(vec![], &out),
            &mut *out_stream,
            &mut *err_stream,
            &fake_ls_remote(env!("CARGO_PKG_VERSION")),
        );
        let error = result.unwrap_err();
        assert!(matches!(error, CliError::Io { .. }), "{format:?}: {error:?}");
        assert!(!dir.path().join("callisto.toml").exists(), "{format:?}");
    }
}
