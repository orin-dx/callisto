/// Tests exercise the write primitives directly rather than through a
/// command handler, so they mint a permit without a dry-run flag to
/// consult. Every non-test caller must go through
/// `ApplyPermit::granted_unless_dry_run`.
fn permit() -> crate::ApplyPermit {
    crate::ApplyPermit::force_for_tests()
}
use super::*;
use crate::{CommandError, CommandOutput};
use std::sync::Mutex;

type ResponseFn = dyn Fn(&[&str]) -> Result<CommandOutput, CommandError> + Send + Sync;

struct FakeRunner {
    calls: Mutex<Vec<Vec<String>>>,
    response: Box<ResponseFn>,
}

impl CommandRunner for FakeRunner {
    fn run(&self, program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        assert_eq!(program, "git");
        self.calls
            .lock()
            .unwrap()
            .push(args.iter().map(|s| s.to_string()).collect());
        (self.response)(args)
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        self.run(program, args, cwd)
    }
}

fn stdout(text: &str) -> GitStdout {
    GitStdout::of(ok(text)).unwrap()
}

fn ok(stdout: impl Into<String>) -> CommandOutput {
    CommandOutput {
        exit_code: Some(0),
        stdout: stdout.into(),
        stderr: String::new(),
    }
}

fn trust_response(root: PathBuf, status: String, detached: bool) -> Box<ResponseFn> {
    Box::new(move |args| match args {
        ["rev-parse", "--show-toplevel"] => Ok(ok(format!("{}\n", root.display()))),
        ["rev-parse", "--show-object-format"] => Ok(ok("sha1\n")),
        ["rev-parse", "--is-shallow-repository"] => Ok(ok("false\n")),
        ["rev-parse", "--verify", "HEAD^{commit}"] => Ok(ok(format!("{}\n", "a".repeat(40)))),
        ["symbolic-ref", "--quiet", "HEAD"] if detached => Ok(CommandOutput {
            exit_code: Some(1),
            stdout: String::new(),
            stderr: String::new(),
        }),
        ["symbolic-ref", "--quiet", "HEAD"] => Ok(ok("refs/heads/main\n")),
        ["status", "--porcelain=v1", "-z", "--untracked-files=all"] => Ok(ok(status.clone())),
        other => panic!("unexpected Git trust command: {other:?}"),
    })
}

#[test]
fn git_commit_trust_evidence_is_root_bound() {
    let temp = tempfile::tempdir().unwrap();
    let expected_root = dunce::canonicalize(temp.path()).unwrap();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: trust_response(temp.path().to_path_buf(), String::new(), true),
    };
    let git = GitAccess::new(temp.path(), &runner);

    let evidence = git.observe_git_commit_trust().unwrap();

    assert_eq!(evidence.canonical_root(), expected_root);
    assert_eq!(evidence.head().as_str(), "a".repeat(40));
    assert_eq!(evidence.head_disposition(), GitHeadDisposition::Detached);
}

#[test]
fn git_commit_trust_rejects_untracked_or_tracked_worktree_entries() {
    let temp = tempfile::tempdir().unwrap();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: trust_response(temp.path().to_path_buf(), "?? release-input.txt\0".to_string(), false),
    };
    let git = GitAccess::new(temp.path(), &runner);

    let error = git
        .observe_git_commit_trust()
        .expect_err("untracked source must reject trust");

    assert!(matches!(error, VcsError::DirtyWorktree { path } if path == "release-input.txt"));
}

#[test]
fn git_commit_trust_names_a_modified_tracked_file() {
    let temp = tempfile::tempdir().unwrap();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: trust_response(temp.path().to_path_buf(), " M Cargo.toml\0".to_string(), true),
    };
    let error = GitAccess::new(temp.path(), &runner)
        .observe_git_commit_trust()
        .expect_err("modified tracked source must reject trust");
    assert!(matches!(error, VcsError::DirtyWorktree { path } if path == "Cargo.toml"));
}

#[test]
fn git_commit_trust_rejects_sha256_or_shallow_repositories() {
    let temp = tempfile::tempdir().unwrap();
    for (arguments, response) in [
        (("--show-object-format", "sha256\n"), "SHA-1 Git object format"),
        (("--is-shallow-repository", "true\n"), "non-shallow Git repository"),
    ] {
        let root = temp.path().to_path_buf();
        let runner = FakeRunner {
            calls: Mutex::new(Vec::new()),
            response: Box::new(move |args| {
                if args == ["rev-parse", arguments.0] {
                    return Ok(ok(arguments.1));
                }
                trust_response(root.clone(), String::new(), true)(args)
            }),
        };
        let error = GitAccess::new(temp.path(), &runner)
            .observe_git_commit_trust()
            .expect_err("unsupported repository trust evidence must reject");
        assert!(error.to_string().contains(response), "got: {error}");
    }
}

/// A failing `git tag --list` for a reason OTHER than "no repository
/// here" (e.g. a corrupted or locked repository) must surface as
/// `Err`, not be silently treated as "zero tags" -- every sibling
/// method on this impl (`head_sha`, `resolve_commit`, ...) already
/// checks `output.success()` before trusting stdout.
#[test]
fn test_list_tags_errors_on_failed_git_invocation() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| {
            Ok(CommandOutput {
                exit_code: Some(128),
                stdout: String::new(),
                stderr: "fatal: unable to read current working directory: No such file or directory".to_string(),
            })
        }),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);

    let result = git.list_tags();

    assert!(
        matches!(result, Err(VcsError::Git(ref msg)) if msg.contains("unable to read current working directory")),
        "expected Err(VcsError::Git(..)) mentioning the failure, got: {result:?}"
    );
}

/// There is no repository to ask for tags, so "no tags" would be a made-up answer.
#[test]
fn test_list_tags_errors_when_there_is_no_git_repository() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| {
            Ok(CommandOutput {
                exit_code: Some(128),
                stdout: String::new(),
                stderr: "fatal: not a git repository (or any of the parent directories): .git".to_string(),
            })
        }),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);

    assert!(matches!(git.list_tags(), Err(VcsError::Git(_))));
}

/// Runs the real `git`, which is the only way to know which exit code means "absent" and which means "broken".
struct RealGit;

impl CommandRunner for RealGit {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        self.run_with_env(program, args, cwd, &[])
    }

    fn run_with_env(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        env: &[(&str, &str)],
    ) -> Result<CommandOutput, CommandError> {
        let output = crate::vcs::tests::hermetic(program)
            .args(args)
            .current_dir(cwd)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap_or(cwd))
            .envs(env.iter().copied())
            .output()
            .map_err(|error| CommandError::Io {
                program: program.to_string(),
                message: error.to_string(),
            })?;
        Ok(CommandOutput {
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        let mut command = crate::vcs::tests::hermetic(program);
        command
            .args(args)
            .current_dir(cwd)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap_or(cwd));
        crate::vcs::tests::output_with_stdin(command, program, stdin)
    }
}

fn real_git(dir: &Path, args: &[&str]) {
    let status = crate::vcs::tests::hermetic("git")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

/// A checkpoint records the working tree, untracked files included, without touching the user's index or
/// working tree; it is never signed, even where signing is forced; a second one is refused.
#[test]
fn a_checkpoint_records_the_tree_leaves_the_user_state_alone_and_is_held_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    real_git(&root, &["init", "-q"]);
    std::fs::write(root.join("a.txt"), "one\n").unwrap();
    real_git(&root, &["add", "a.txt"]);
    real_git(&root, &["commit", "-q", "-m", "one"]);
    // Signing is forced and would fail, as with a missing key.
    real_git(&root, &["config", "commit.gpgsign", "true"]);
    real_git(&root, &["config", "gpg.program", "false"]);
    std::fs::write(root.join("a.txt"), "staged\n").unwrap();
    real_git(&root, &["add", "a.txt"]);
    std::fs::write(root.join("a.txt"), "staged\nunstaged\n").unwrap();
    std::fs::write(root.join("new.md"), "untracked\n").unwrap();
    let git = GitAccess::new(root.clone(), &RealGit);
    let status = |args: &[&str]| {
        let out = crate::vcs::tests::hermetic("git")
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let before = (status(&["status", "--porcelain"]), status(&["diff", "--cached"]));

    let facts = git.checkpoint_facts("9.9.9").unwrap();
    git.create_checkpoint(super::super::VERSION_CHECKPOINT, &facts, "2026-01-02")
        .unwrap();

    assert_eq!(
        (status(&["status", "--porcelain"]), status(&["diff", "--cached"])),
        before
    );
    let recorded = git.checkpoint(super::super::VERSION_CHECKPOINT).unwrap().unwrap();
    assert_eq!(recorded.facts, facts);
    assert_eq!(recorded.date, "2026-01-02");
    let rev = recorded.commit.as_str().to_string();
    assert_eq!(
        git.read_at(&rev, Path::new("a.txt")).unwrap().as_deref(),
        Some("staged\nunstaged\n")
    );
    assert_eq!(
        git.read_at(&rev, Path::new("new.md")).unwrap().as_deref(),
        Some("untracked\n")
    );
    assert_eq!(
        git.read_at(&format!("{rev}^2"), Path::new("a.txt")).unwrap().as_deref(),
        Some("staged\n"),
        "the second parent records the index"
    );
    assert!(matches!(
        git.create_checkpoint(super::super::VERSION_CHECKPOINT, &facts, "2026-01-02"),
        Err(VcsError::CheckpointHeld { .. })
    ));
    git.delete_checkpoint(super::super::VERSION_CHECKPOINT).unwrap();
    assert!(git.checkpoint(super::super::VERSION_CHECKPOINT).unwrap().is_none());
}

/// An export holds the committed tree through the root attributes' filters, whatever the sparse checkout, and leaves
/// the user's index and working tree as they were.
#[test]
fn an_export_writes_the_committed_tree_and_leaves_the_user_state_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    real_git(&root, &["init", "-q"]);
    real_git(&root, &["config", "filter.up.smudge", "tr a-z A-Z"]);
    real_git(&root, &["config", "filter.up.clean", "cat"]);
    std::fs::create_dir_all(root.join("pkg/src")).unwrap();
    std::fs::write(root.join(".gitattributes"), "*.dat filter=up\n").unwrap();
    std::fs::write(root.join("pkg/src/a.py"), "committed\n").unwrap();
    std::fs::write(root.join("pkg/src/data.dat"), "hello\n").unwrap();
    std::fs::write(root.join("other.txt"), "other\n").unwrap();
    real_git(&root, &["add", "."]);
    real_git(&root, &["commit", "-q", "-m", "one"]);
    real_git(&root, &["sparse-checkout", "set", "--cone", "pkg"]);
    std::fs::write(root.join("pkg/src/a.py"), "edited\n").unwrap();
    let status = || {
        let out = crate::vcs::tests::hermetic("git")
            .args(["status", "--porcelain", "--untracked-files=all"])
            .current_dir(&root)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let before = status();
    let dest = tempfile::tempdir().unwrap();

    GitAccess::new(root.clone(), &RealGit)
        .export_tree("HEAD", dest.path())
        .unwrap();

    let read = |path: &str| std::fs::read_to_string(dest.path().join(path)).unwrap();
    assert_eq!(read("pkg/src/a.py"), "committed\n");
    assert_eq!(read("pkg/src/data.dat"), "HELLO\n");
    assert_eq!(read("other.txt"), "other\n");
    assert_eq!(status(), before);
}

#[test]
fn probes_tell_an_absent_answer_from_a_failure_against_real_git() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    real_git(&root, &["init", "-q"]);
    let git = GitAccess::new(root.clone(), &RealGit);

    // No commits yet: nothing resolves, nothing was added, and none of that is an error.
    assert_eq!(git.resolve_commit("HEAD").unwrap(), None);
    assert_eq!(git.commit_adding(Path::new("a.txt")).unwrap(), None);

    std::fs::write(root.join("a.txt"), "hello needle").unwrap();
    real_git(&root, &["add", "a.txt"]);
    real_git(&root, &["commit", "-q", "-m", "one"]);
    real_git(&root, &["config", "color.grep", "always"]);

    assert!(git.resolve_commit("HEAD").unwrap().is_some());
    assert_eq!(git.resolve_commit("no-such-ref").unwrap(), None);
    assert!(git.path_exists_at("HEAD", Path::new("a.txt")).unwrap());
    assert!(!git.path_exists_at("HEAD", Path::new("nope.txt")).unwrap());
    assert!(!git.path_exists_at("no-such-ref", Path::new("a.txt")).unwrap());
    assert_eq!(
        git.read_at("HEAD", Path::new("a.txt")).unwrap().as_deref(),
        Some("hello needle")
    );
    assert_eq!(git.read_at("HEAD", Path::new("nope.txt")).unwrap(), None);
    let named_a = [Pathspec::named_anywhere("a.txt")];
    assert_eq!(
        git.files_containing_at("HEAD", &["NEEDLE"], &named_a).unwrap(),
        [PathBuf::from("a.txt")]
    );
    assert!(git
        .files_containing_at("HEAD", &["absent"], &named_a)
        .unwrap()
        .is_empty());
    assert!(git
        .files_containing_at("HEAD", &["needle"], &[Pathspec::named_anywhere("[a].txt")])
        .unwrap()
        .is_empty());
    assert!(git.commit_adding(Path::new("a.txt")).unwrap().is_some());
    assert_eq!(git.commit_adding(Path::new("nope.txt")).unwrap(), None);

    // A searched revision that does not exist is a failure, not "no matches".
    assert!(git.files_containing_at("no-such-ref", &["needle"], &named_a).is_err());
}

#[test]
fn probes_fail_loudly_outside_a_git_repository_against_real_git() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let git = GitAccess::new(root, &RealGit);

    assert!(git.resolve_commit("HEAD").is_err());
    assert!(git.path_exists_at("HEAD", Path::new("a.txt")).is_err());
    assert!(git.read_at("HEAD", Path::new("a.txt")).is_err());
    assert!(git
        .files_containing_at("HEAD", &["x"], &[Pathspec::named_anywhere("a")])
        .is_err());
    assert!(git.commit_adding(Path::new("a.txt")).is_err());
    assert!(git.list_tags().is_err());
}

#[test]
fn test_resolve_commit_returns_none_on_failed_rev_parse() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| {
            Ok(CommandOutput {
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            })
        }),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);

    assert_eq!(git.resolve_commit("missing-tag").unwrap(), None);
}

#[test]
fn test_resolve_commit_parses_sha_on_success() {
    let sha = "a".repeat(40);
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(move |_args| Ok(ok(format!("{}\n", "a".repeat(40))))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);

    assert_eq!(
        git.resolve_commit("v1.0.0").unwrap(),
        Some(CommitSha::parse(&sha).unwrap())
    );
}

/// An empty `git rev-parse --show-toplevel` result is a distinct, typed
/// [`VcsError::InvalidRepositoryRoot`] (E303), not the generic `VcsError::Git`.
#[test]
fn canonical_git_root_rejects_an_empty_root() {
    let err = canonical_git_root(Path::new("")).expect_err("empty root must fail");
    assert!(matches!(err, VcsError::InvalidRepositoryRoot { .. }), "got {err:?}");
    assert_eq!(
        miette::Diagnostic::code(&err).map(|c| c.to_string()),
        Some("E303".to_string())
    );
}

/// `git rev-parse HEAD` returning a value that is not a valid commit SHA is a
/// distinct, typed [`VcsError::InvalidCommitSha`] (E302), not the generic `VcsError::Git`.
#[test]
fn head_sha_rejects_a_malformed_sha() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| Ok(ok("not-a-sha\n"))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let err = git.head_sha().expect_err("malformed SHA must fail");
    assert!(matches!(err, VcsError::InvalidCommitSha { .. }), "got {err:?}");
    assert_eq!(
        miette::Diagnostic::code(&err).map(|c| c.to_string()),
        Some("E302".to_string())
    );
}

/// A runner that pipes input, answering `cat-file --batch-check` with `answer`.
fn batch_check_runner(answer: String) -> FakeRunner {
    FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(move |_args| Ok(ok(answer.clone()))),
    }
}

#[test]
fn object_ids_reports_each_id_and_each_missing_object_in_order() {
    let id = "a".repeat(40);
    let runner = batch_check_runner(format!("{id} tree 100\nHEAD:gone missing\n"));
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let specs = vec!["HEAD:crates/a".to_owned(), "HEAD:gone".to_owned()];

    assert_eq!(git.object_ids(&specs).unwrap(), vec![Some(id), None]);
}

#[test]
fn object_ids_rejects_an_answer_that_is_not_one_line_per_object() {
    let runner = batch_check_runner(format!("{} tree 100\n", "a".repeat(40)));
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let specs = vec!["HEAD:a".to_owned(), "HEAD:b".to_owned()];

    let err = git.object_ids(&specs).expect_err("a short answer must fail");
    assert!(matches!(err, VcsError::MalformedLogOutput { .. }), "got {err:?}");
}

#[test]
fn object_ids_rejects_an_answer_that_is_not_an_object_id() {
    let runner = batch_check_runner("HEAD:a ambiguous\n".to_owned());
    let git = GitAccess::new(PathBuf::from("."), &runner);

    let err = git
        .object_ids(&["HEAD:a".to_owned()])
        .expect_err("an ambiguous name must fail");
    assert!(matches!(err, VcsError::MalformedLogOutput { .. }), "got {err:?}");
}

/// A `git log` record with no message after its sha is a distinct, typed [`VcsError::MalformedLogOutput`] (E301).
#[test]
fn commits_since_rejects_a_record_with_no_field_separator() {
    let stdout = format!("\0{}\0", "a".repeat(40));
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(move |_args| Ok(ok(stdout.clone()))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let err = git
        .commits_since(None, &[])
        .expect_err("missing field separator must fail");
    assert!(matches!(err, VcsError::MalformedLogOutput { .. }), "got {err:?}");
    assert_eq!(
        miette::Diagnostic::code(&err).map(|c| c.to_string()),
        Some("E301".to_string())
    );
}

#[test]
fn test_commits_since_builds_since_range_and_pathspec_args() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| Ok(ok(""))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);

    let sha = "c".repeat(40);
    git.commits_since(Some(&sha), &[PathBuf::from("crates/pkg-a")]).unwrap();

    let calls = runner.calls.lock().unwrap();
    let args = &calls[0];
    assert!(args.contains(&"--no-merges".to_string()));
    assert!(args.contains(&"--full-history".to_string()));
    assert!(args.contains(&format!("{sha}..HEAD")));
    assert!(args.contains(&"--".to_string()));
    assert!(args.contains(&":(literal)crates/pkg-a".to_string()));
}

#[test]
fn test_commits_since_propagates_git_log_failure_instead_of_unbounded_walk() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|args| {
            Ok(if args[0] == "rev-parse" {
                CommandOutput {
                    exit_code: Some(1),
                    stdout: String::new(),
                    stderr: String::new(),
                }
            } else {
                CommandOutput {
                    exit_code: Some(128),
                    stdout: String::new(),
                    stderr: "fatal: bad revision 'missing-ref..HEAD'".to_string(),
                }
            })
        }),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);

    let result = git.commits_since(Some("missing-ref"), &[]);

    assert!(
        matches!(result, Err(VcsError::RefNotFound { .. })),
        "an unresolvable since_ref must surface as Err, not silently degrade to an \
             unbounded walk; got {result:?}"
    );
}

#[test]
fn test_create_tag_annotated_shells_expected_args() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| Ok(ok(""))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let sha = CommitSha::parse(&"d".repeat(40)).unwrap();

    git.create_tag(
        "pkg-a@1.0.0",
        &sha,
        Some("Release pkg-a@1.0.0"),
        crate::vcs::TagSignPolicy::RespectRepoConfig,
        &permit(),
    )
    .unwrap();

    let calls = runner.calls.lock().unwrap();
    assert_eq!(calls[0], vec!["var", "GIT_COMMITTER_IDENT"]);
    assert_eq!(
        calls[1],
        vec![
            "tag",
            "-a",
            "-m",
            "Release pkg-a@1.0.0",
            "--",
            "pkg-a@1.0.0",
            sha.as_str(),
        ]
    );
}

#[test]
fn test_create_tag_lightweight_shells_expected_args() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| Ok(ok(""))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let sha = CommitSha::parse(&"e".repeat(40)).unwrap();

    git.create_tag(
        "pkg-a@1.0.0",
        &sha,
        None,
        crate::vcs::TagSignPolicy::RespectRepoConfig,
        &permit(),
    )
    .unwrap();

    let calls = runner.calls.lock().unwrap();
    assert_eq!(calls[0], vec!["tag", "--", "pkg-a@1.0.0", sha.as_str()]);
}

/// `ForceUnsigned` must add `--no-sign` before the `--` argv separator,
/// alongside it rather than instead of it -- both safety properties
/// (the durable release executor's CI-signing workaround and the
/// flag-injection guard) must hold together.
#[test]
fn test_create_tag_force_unsigned_adds_no_sign_before_separator() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| Ok(ok(""))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let sha = CommitSha::parse(&"a".repeat(40)).unwrap();

    git.create_tag(
        "pkg-a@1.0.0",
        &sha,
        Some("Release pkg-a@1.0.0"),
        crate::vcs::TagSignPolicy::ForceUnsigned,
        &permit(),
    )
    .unwrap();

    let calls = runner.calls.lock().unwrap();
    assert_eq!(calls[0], vec!["var", "GIT_COMMITTER_IDENT"]);
    assert_eq!(
        calls[1],
        vec![
            "tag",
            "-a",
            "-m",
            "Release pkg-a@1.0.0",
            "--no-sign",
            "--",
            "pkg-a@1.0.0",
            sha.as_str(),
        ]
    );
}

#[test]
fn test_head_sha_returns_current_head_commit() {
    let sha = "a".repeat(40);
    let sha_clone = sha.clone();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(move |_args| Ok(ok(format!("{}\n", sha_clone)))),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);

    let result = git.head_sha().unwrap();
    assert_eq!(result.as_str(), sha);
    assert_eq!(*runner.calls.lock().unwrap(), vec![vec!["rev-parse", "HEAD"]]);
}

#[test]
fn test_head_sha_propagates_git_failure() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_args| {
            Ok(CommandOutput {
                exit_code: Some(128),
                stdout: String::new(),
                stderr: "fatal: not a git repository".to_string(),
            })
        }),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    assert!(matches!(git.head_sha(), Err(VcsError::Git(_))));
}

/// A leaking authenticated remote URL in `git`'s stderr (the realistic
/// GitHub Actions shape: `https://x-access-token:TOKEN@github.com/...`)
/// must not survive into a `VcsError` from any of the four operations
/// that embed raw subprocess stderr.
fn leaky_response(_args: &[&str]) -> Result<CommandOutput, CommandError> {
    Ok(CommandOutput {
        exit_code: Some(128),
        stdout: String::new(),
        stderr: "fatal: unable to access 'https://x-access-token:ghs_leaked_secret@github.com/org/repo.git/': The requested URL returned error: 403".to_string(),
    })
}

#[test]
fn head_sha_failure_redacts_credential() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(leaky_response),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let err = git.head_sha().expect_err("must fail");
    let rendered = format!("{err}");
    assert!(!rendered.contains("ghs_leaked_secret"), "got: {rendered}");
    assert!(rendered.contains("[REDACTED]"), "got: {rendered}");
}

#[test]
fn commits_since_failure_redacts_credential() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(leaky_response),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let err = git.commits_since(None, &[]).expect_err("must fail");
    let rendered = format!("{err}");
    assert!(!rendered.contains("ghs_leaked_secret"), "got: {rendered}");
    assert!(rendered.contains("[REDACTED]"), "got: {rendered}");
}

#[test]
fn create_tag_failure_redacts_credential() {
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(leaky_response),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    let sha = CommitSha::parse(&"a".repeat(40)).unwrap();
    let err = git
        .create_tag(
            "v1.0.0",
            &sha,
            None,
            crate::vcs::TagSignPolicy::RespectRepoConfig,
            &permit(),
        )
        .expect_err("must fail");
    let rendered = format!("{err}");
    assert!(!rendered.contains("ghs_leaked_secret"), "got: {rendered}");
    assert!(rendered.contains("[REDACTED]"), "got: {rendered}");
}

#[test]
fn parse_raw_diff_z_parses_modes_status_and_odd_paths() {
    let raw = [
        ":000000 100644 0000000000000000000000000000000000000000 1111111111111111111111111111111111111111 A",
        "VERSION",
        ":100644 100644 2222222222222222222222222222222222222222 3333333333333333333333333333333333333333 M",
        "path with spaces/файл.txt",
        ":100644 000000 4444444444444444444444444444444444444444 0000000000000000000000000000000000000000 D",
        ".changeset/old-entry.md",
        ":100644 120000 5555555555555555555555555555555555555555 6666666666666666666666666666666666666666 T",
        "was-a-file-now-a-symlink",
        ":000000 100644 0000000000000000000000000000000000000000 7777777777777777777777777777777777777777 U",
        "conflicted.txt",
    ]
    .join("\0")
        + "\0";

    let entries = parse_raw_diff_z(&stdout(&raw)).unwrap();
    assert_eq!(entries.len(), 5);

    assert_eq!(entries[0].path, "VERSION");
    assert_eq!(entries[0].status, 'A');
    assert_eq!(entries[0].new_mode, Some(0o100644));

    assert_eq!(entries[1].path, "path with spaces/файл.txt");
    assert_eq!(entries[1].status, 'M');

    assert_eq!(entries[2].path, ".changeset/old-entry.md");
    assert_eq!(entries[2].status, 'D');
    assert_eq!(entries[2].new_mode, None, "a deletion has no post-image mode");

    assert_eq!(entries[3].status, 'T');
    assert_eq!(entries[3].new_mode, Some(0o120000));

    assert_eq!(entries[4].status, 'U');

    assert_eq!(staged_change_kind('A'), StagedChangeKindV1::Added);
    assert_eq!(staged_change_kind('M'), StagedChangeKindV1::Modified);
    assert_eq!(staged_change_kind('D'), StagedChangeKindV1::Deleted);
    assert_eq!(staged_change_kind('T'), StagedChangeKindV1::TypeChanged);
    assert_eq!(staged_change_kind('U'), StagedChangeKindV1::Unmerged);
    assert_eq!(staged_change_kind('R'), StagedChangeKindV1::Renamed);
    assert_eq!(staged_change_kind('C'), StagedChangeKindV1::Copied);
    assert_eq!(
        staged_change_kind('X'),
        StagedChangeKindV1::Unmerged,
        "an unrecognized status must fail closed via Unmerged, not panic or silently pass through"
    );
}

#[test]
fn parse_raw_diff_z_rejects_truncated_or_malformed_input() {
    for (raw, reason) in [
        (":100644 100644 aaa bbb M\0", "metadata with no following path"),
        ("not-a-metadata-line\0path\0", "missing leading colon"),
        (":bad M\0path\0", "too few metadata fields"),
    ] {
        let err = parse_raw_diff_z(&stdout(raw)).err();
        assert!(
            matches!(err, Some(VcsError::MalformedDiffOutput { .. })),
            "{reason}: got {err:?}"
        );
    }
}

/// An unparseable Git mode octal in `--raw -z` output is a distinct, typed
/// [`VcsError::MalformedDiffOutput`] (E300), not the generic `VcsError::Git`.
#[test]
fn parse_raw_diff_z_rejects_invalid_mode() {
    let raw =
        ":000000 zzzzzz 0000000000000000000000000000000000000000 1111111111111111111111111111111111111111 A\0VERSION\0";
    let err = parse_raw_diff_z(&stdout(raw)).err();
    assert!(matches!(err, Some(VcsError::MalformedDiffOutput { .. })), "got {err:?}");
    assert_eq!(
        err.and_then(|e| miette::Diagnostic::code(&e).map(|c| c.to_string())),
        Some("E300".to_string())
    );
}

#[test]
fn staged_changes_since_reads_worktree_bytes_and_marks_deletions() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("VERSION"), b"1.2.3\r\n").unwrap();
    std::fs::create_dir_all(temp.path().join("pkg")).unwrap();
    let binary: Vec<u8> = (0..=255u8).collect();
    std::fs::write(temp.path().join("pkg/binary.bin"), &binary).unwrap();

    let base = CommitSha::parse(&"0".repeat(40)).unwrap();
    let raw = [
        ":000000 100644 0000000000000000000000000000000000000000 1111111111111111111111111111111111111111 A",
        "VERSION",
        ":000000 100644 0000000000000000000000000000000000000000 2222222222222222222222222222222222222222 A",
        "pkg/binary.bin",
        ":100644 000000 3333333333333333333333333333333333333333 0000000000000000000000000000000000000000 D",
        ".changeset/old-entry.md",
    ]
    .join("\0")
        + "\0";

    let root = temp.path().to_path_buf();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(move |args| match args {
            ["rev-parse", "--show-toplevel"] => Ok(ok(format!("{}\n", root.display()))),
            ["diff", "--cached", "--raw", "-z", "--no-renames", "--no-abbrev", sha] if sha == &"0".repeat(40) => {
                Ok(ok(raw.clone()))
            }
            ["hash-object", "--no-filters", "--stdin-paths"] => {
                Ok(ok(format!("{}\n{}\n", "1".repeat(40), "2".repeat(40))))
            }
            other => panic!("unexpected command: {other:?}"),
        }),
    };
    let git = GitAccess::new(temp.path(), &runner);

    let changes = git.staged_changes_since(&base).unwrap();
    assert_eq!(changes.len(), 3);

    let version = changes.iter().find(|c| c.path == "VERSION").unwrap();
    assert_eq!(version.kind, StagedChangeKindV1::Added);
    assert_eq!(version.new_mode, Some(0o100644));
    assert_eq!(version.contents.as_deref(), Some(b"1.2.3\r\n".as_slice()));

    let bin = changes.iter().find(|c| c.path == "pkg/binary.bin").unwrap();
    assert_eq!(bin.contents.as_deref(), Some(binary.as_slice()));

    let deleted = changes.iter().find(|c| c.path == ".changeset/old-entry.md").unwrap();
    assert_eq!(deleted.kind, StagedChangeKindV1::Deleted);
    assert_eq!(deleted.new_mode, None);
    assert_eq!(deleted.contents, None, "a deletion must carry no contents to read");
}

/// A worktree read must fail if its bytes hash to a different blob than `--raw`'s post-image sha.
#[test]
fn staged_changes_since_rejects_a_worktree_blob_mismatch() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("VERSION"), b"1.2.3\n").unwrap();

    let base = CommitSha::parse(&"0".repeat(40)).unwrap();
    let raw = [
        ":000000 100644 0000000000000000000000000000000000000000 1111111111111111111111111111111111111111 A",
        "VERSION",
    ]
    .join("\0")
        + "\0";

    let root = temp.path().to_path_buf();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(move |args| match args {
            ["rev-parse", "--show-toplevel"] => Ok(ok(format!("{}\n", root.display()))),
            ["diff", "--cached", "--raw", "-z", "--no-renames", "--no-abbrev", sha] if sha == &"0".repeat(40) => {
                Ok(ok(raw.clone()))
            }
            // A different sha than the `--raw` entry claims: the worktree read does not match the staged content.
            ["hash-object", "--no-filters", "--stdin-paths"] => Ok(ok(format!("{}\n", "9".repeat(40)))),
            other => panic!("unexpected command: {other:?}"),
        }),
    };
    let git = GitAccess::new(temp.path(), &runner);

    let result = git.staged_changes_since(&base);

    assert!(
        matches!(
            result,
            Err(VcsError::StagedContentMismatch { ref path, ref expected_sha })
                if path == "VERSION" && expected_sha == &"1".repeat(40)
        ),
        "got {result:?}"
    );
}

/// Many paths cost one `git log`, and each path's commits come back newest first, merged across paths.
#[test]
fn first_parent_commits_by_path_reads_every_path_in_one_log() {
    let temp = tempfile::tempdir().unwrap();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|_| {
            Ok(ok(
                "\0c3\0\na/Cargo.toml\0Cargo.toml\0\0c2\0\nb/Cargo.toml\0odd\u{1}name\0\0c1\0\nCargo.toml\0a/Cargo.toml\0",
            ))
        }),
    };
    let git = GitAccess::new(temp.path(), &runner);
    let paths = ["a/Cargo.toml", "b/Cargo.toml", "Cargo.toml"].map(PathBuf::from);

    let touches = git.first_parent_commits_by_path(&paths).unwrap();

    assert_eq!(touches.touching(&paths[..1]), ["c3", "c1"]);
    assert_eq!(touches.touching(&paths[1..2]), ["c2"]);
    assert_eq!(
        touches.touching(&[paths[1].clone(), paths[2].clone()]),
        ["c3", "c2", "c1"]
    );
    assert!(touches.touching(&[PathBuf::from("none/Cargo.toml")]).is_empty());
    assert_eq!(touches.touching(&[PathBuf::from("odd\u{1}name")]), ["c2"]);
    let calls = runner.calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].contains(&"log".to_owned()), "{calls:?}");
}

#[test]
fn first_parent_commits_by_path_without_paths_runs_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(|args| panic!("unexpected command: {args:?}")),
    };

    let touches = GitAccess::new(temp.path(), &runner)
        .first_parent_commits_by_path(&[])
        .unwrap();

    assert!(touches.touching(&[PathBuf::from("Cargo.toml")]).is_empty());
}

/// `a.txt` added in the root commit, and `b.txt` landed on `main` by a merge commit.
fn merge_history() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    real_git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("a.txt"), "1\n").unwrap();
    real_git(&root, &["add", "a.txt"]);
    real_git(&root, &["commit", "-q", "-m", "a"]);
    real_git(&root, &["switch", "-q", "-c", "side"]);
    std::fs::write(root.join("b.txt"), "1\n").unwrap();
    real_git(&root, &["add", "b.txt"]);
    real_git(&root, &["commit", "-q", "-m", "b"]);
    real_git(&root, &["switch", "-q", "main"]);
    std::fs::write(root.join("a.txt"), "2\n").unwrap();
    real_git(&root, &["commit", "-q", "-am", "a again"]);
    real_git(&root, &["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    (dir, root)
}

/// A rename's history: `old.txt` created, renamed to `new.txt`, then `new.txt` changed, in a repository whose
/// configuration follows renames for single-path logs.
fn renamed_under_log_follow() -> (tempfile::TempDir, PathBuf, [String; 3]) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    real_git(&root, &["init", "-q", "-b", "main"]);
    real_git(&root, &["config", "log.follow", "true"]);
    std::fs::write(root.join("old.txt"), "one\ntwo\nthree\n").unwrap();
    real_git(&root, &["add", "old.txt"]);
    real_git(&root, &["commit", "-q", "-m", "create"]);
    real_git(&root, &["mv", "old.txt", "new.txt"]);
    real_git(&root, &["commit", "-q", "-m", "rename"]);
    std::fs::write(root.join("new.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    real_git(&root, &["commit", "-q", "-am", "change"]);
    let sha = |rev: &str| {
        let out = crate::vcs::tests::hermetic("git")
            .args(["rev-parse", rev])
            .current_dir(&root)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let shas = [sha("HEAD~2"), sha("HEAD~1"), sha("HEAD")];
    (dir, root, shas)
}

/// A path's history is the commits that changed that path: a configured `log.follow` does not reach back past a
/// rename, and the answer for one path does not depend on which other paths are asked about with it.
#[test]
fn path_histories_ignore_log_follow_and_rename_pairing() {
    let (_dir, root, [create, rename, change]) = renamed_under_log_follow();
    let git = GitAccess::new(root, &RealGit);
    let (old, new) = (PathBuf::from("old.txt"), PathBuf::from("new.txt"));

    let shas = |commits: Vec<GitCommit>| {
        commits
            .into_iter()
            .map(|c| c.sha.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shas(git.commits_since(None, std::slice::from_ref(&new)).unwrap()),
        [change.clone(), rename.clone()]
    );
    assert_eq!(
        git.first_parent_commits_touching(std::slice::from_ref(&new)).unwrap(),
        [change.clone(), rename.clone()]
    );
    assert_eq!(git.commit_adding(&new).unwrap().as_deref(), Some(rename.as_str()));
    let alone = git.first_parent_commits_by_path(std::slice::from_ref(&old)).unwrap();
    let both = git.first_parent_commits_by_path(&[old.clone(), new.clone()]).unwrap();
    assert_eq!(
        alone.touching(std::slice::from_ref(&old)),
        [rename.as_str(), create.as_str()]
    );
    assert_eq!(
        both.touching(std::slice::from_ref(&old)),
        [rename.as_str(), create.as_str()]
    );
    assert_eq!(
        both.touching(std::slice::from_ref(&new)),
        [change.as_str(), rename.as_str()]
    );
}

/// A configured `log.diffMerges` does not hide the files a first-parent merge changed.
#[test]
fn first_parent_history_ignores_diff_merges_config() {
    let (_dir, root) = merge_history();
    let git = GitAccess::new(root.clone(), &RealGit);
    let b = [PathBuf::from("b.txt")];
    let expected: Vec<String> = git
        .first_parent_commits_by_path(&b)
        .unwrap()
        .touching(&b)
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(expected.len(), 1, "{expected:?}");

    real_git(&root, &["config", "log.diffMerges", "off"]);
    assert_eq!(git.first_parent_commits_by_path(&b).unwrap().touching(&b), expected);
}

/// A configured `log.showRoot=false` does not hide a file the initial commit added.
#[test]
fn commit_adding_ignores_show_root_config() {
    let (_dir, root) = merge_history();
    let git = GitAccess::new(root.clone(), &RealGit);
    let expected = git.commit_adding(Path::new("a.txt")).unwrap();
    assert!(expected.is_some());

    real_git(&root, &["config", "log.showRoot", "false"]);
    assert_eq!(git.commit_adding(Path::new("a.txt")).unwrap(), expected);
}

#[test]
fn parse_name_status_accepts_only_unambiguous_statuses() {
    assert_eq!(
        parse_name_status(&stdout("M\0Cargo.toml\0D\0.changeset/release.md\0A\0p\u{fc}ber/a\tb\0")).unwrap(),
        vec![
            ("M".to_string(), "Cargo.toml".to_string()),
            ("D".to_string(), ".changeset/release.md".to_string()),
            ("A".to_string(), "p\u{fc}ber/a\tb".to_string()),
        ]
    );
    assert!(matches!(
        parse_name_status(&stdout("R100\0old\0new\0")),
        Err(VcsError::MalformedDiffOutput { .. })
    ));
    assert!(matches!(
        parse_name_status(&stdout("M\0")),
        Err(VcsError::MalformedDiffOutput { .. })
    ));
}

#[test]
fn parent_commit_diff_tree_and_relative_prefix_work_against_real_git() {
    let (_dir, root) = merge_history();
    let git = GitAccess::new(&root, &RealGit);
    let head = git.head_sha().unwrap();
    let parent = git.parent_commit(&head).unwrap();
    assert_ne!(head, parent);
    assert_eq!(git.relative_prefix().unwrap(), "");

    let diff = git.diff_tree_name_status(&parent, &head).unwrap();
    assert_eq!(diff, vec![("A".to_string(), "b.txt".to_string())]);
}

#[test]
fn remote_head_ref_and_resolve_remote_tag_parse_ls_remote_output() {
    let tag_sha = "1".repeat(40);
    let commit_sha = "2".repeat(40);
    let commit_sha_resp = commit_sha.clone();
    let runner = FakeRunner {
        calls: Mutex::new(Vec::new()),
        response: Box::new(move |args| match args {
            ["ls-remote", "--symref", "origin", "HEAD"] => {
                Ok(ok(format!("ref: refs/heads/main\tHEAD\n{commit_sha_resp}\tHEAD\n")))
            }
            ["ls-remote", "https://example.invalid/repo.git", "refs/tags/v1.0.0", "refs/tags/v1.0.0^{}"] => Ok(ok(
                format!("{tag_sha}\trefs/tags/v1.0.0\n{commit_sha_resp}\trefs/tags/v1.0.0^{{}}\n"),
            )),
            other => panic!("unexpected args: {other:?}"),
        }),
    };
    let git = GitAccess::new(PathBuf::from("."), &runner);
    assert_eq!(
        git.remote_head_ref("origin", Duration::from_secs(5)).as_deref(),
        Some("refs/heads/main")
    );
    let resolved = git
        .resolve_remote_tag("https://example.invalid/repo.git", "v1.0.0", Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert_eq!(resolved.as_str(), commit_sha);
}

#[test]
fn read_index_tree_entry_names_and_staged_paths_work_against_real_git() {
    let (_dir, root) = merge_history();
    let git = GitAccess::new(&root, &RealGit);
    assert_eq!(
        git.tree_entry_names("HEAD", Path::new("missing")).unwrap(),
        Vec::<String>::new()
    );
    let entries = git.tree_entry_names("HEAD", Path::new(".")).unwrap();
    assert!(entries.contains(&"a.txt".to_string()), "{entries:?}");
    assert!(entries.contains(&"b.txt".to_string()), "{entries:?}");

    std::fs::write(root.join("a.txt"), "staged\n").unwrap();
    git.stage_paths(&[Path::new("a.txt")], &permit()).unwrap();
    assert_eq!(git.read_index(Path::new("a.txt")).unwrap().as_deref(), Some("staged\n"));
    assert_eq!(
        git.staged_paths_differing_from("HEAD", &[]).unwrap(),
        vec![PathBuf::from("a.txt")]
    );
}

#[test]
fn staged_changes_since_verifies_multiple_files_in_one_hash_object_call() {
    let (_dir, root) = merge_history();
    let head = GitAccess::new(&root, &RealGit).resolve_commit("HEAD").unwrap().unwrap();
    for i in 0..5 {
        let name = format!("f{i}.txt");
        std::fs::write(root.join(&name), format!("content {i}\n")).unwrap();
        GitAccess::new(&root, &RealGit)
            .stage_paths(&[Path::new(&name)], &permit())
            .unwrap();
    }

    struct CountingRealGit(Mutex<Vec<Vec<String>>>);
    impl CommandRunner for CountingRealGit {
        fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
            self.0
                .lock()
                .unwrap()
                .push(args.iter().map(|s| (*s).to_owned()).collect());
            RealGit.run(program, args, cwd)
        }
        fn run_with_stdin(
            &self,
            program: &str,
            args: &[&str],
            cwd: &Path,
            stdin: &[u8],
        ) -> Result<CommandOutput, CommandError> {
            self.0
                .lock()
                .unwrap()
                .push(args.iter().map(|s| (*s).to_owned()).collect());
            RealGit.run_with_stdin(program, args, cwd, stdin)
        }
    }

    let runner = CountingRealGit(Mutex::new(Vec::new()));
    let git = GitAccess::new(&root, &runner);
    let changes = git.staged_changes_since(&head).unwrap();
    assert_eq!(changes.len(), 5);
    let hash_object_calls = runner
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|args| args.first().map(String::as_str) == Some("hash-object"))
        .count();
    assert_eq!(hash_object_calls, 1, "expected 1 batched hash-object call");
}

#[test]
fn paths_differing_between_batch_and_commits_since_many_match_individual_queries() {
    let (_dir, root) = merge_history();
    let git = GitAccess::new(&root, &RealGit);
    let head = git.resolve_commit("HEAD").unwrap().unwrap();
    let parent = git.resolve_commit("HEAD~1").unwrap().unwrap();
    let older = git.resolve_commit("HEAD~2").unwrap().unwrap();

    let batch = git
        .paths_differing_between_batch(&[older.as_str(), parent.as_str(), head.as_str()], head.as_str())
        .unwrap();
    for base in [&older, &parent, &head] {
        let single = git.paths_differing_from(base.as_str(), &[]).unwrap();
        let batched = batch.get(base.as_str()).cloned().unwrap_or_default();
        assert_eq!(batched, single, "base={}", base.as_str());
    }

    let many = git
        .commits_since_many(&[Some(&older), Some(&parent), Some(&head), Some(&older), None], &[])
        .unwrap();
    for (since, indices) in [
        Some(older.as_str()),
        Some(parent.as_str()),
        Some(head.as_str()),
        Some(older.as_str()),
        None,
    ]
    .into_iter()
    .zip(many.per_ref)
    {
        let batched: Vec<_> = indices.into_iter().map(|i| many.commits[i].clone()).collect();
        let single = git.commits_since(since, &[]).unwrap();
        assert_eq!(batched, single, "since={since:?}");
    }

    // Annotated tag object SHA peels cleanly to its target commit.
    real_git(&root, &["tag", "-a", "-m", "v1", "v1", parent.as_str()]);
    let tag_sha = CommitSha::parse(
        RealGit
            .run("git", &["rev-parse", "v1"], &root)
            .unwrap()
            .stdout_trimmed(),
    )
    .unwrap();
    let peeled = git.commits_since_many(&[Some(&tag_sha)], &[]).unwrap();
    let peeled_commits: Vec<_> = peeled.per_ref[0].iter().map(|&i| peeled.commits[i].clone()).collect();
    assert_eq!(peeled_commits, git.commits_since(Some(parent.as_str()), &[]).unwrap());
}

#[test]
fn git_access_rejects_leading_dash_revisions_without_running_git() {
    struct PanicRunner;
    impl CommandRunner for PanicRunner {
        fn run(&self, program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
            panic!("runner must not be called for flag-like revision: {program} {args:?}");
        }
        fn run_with_stdin(
            &self,
            program: &str,
            args: &[&str],
            _cwd: &Path,
            _stdin: &[u8],
        ) -> Result<CommandOutput, CommandError> {
            panic!("runner must not be called for flag-like revision: {program} {args:?}");
        }
    }

    let git = GitAccess::new(Path::new("."), &PanicRunner);
    let flag = "--output=/tmp/pwn";
    assert!(matches!(git.commit_time(flag), Err(VcsError::Git(_))));
    assert!(matches!(
        git.show_at(flag, Path::new("Cargo.toml")),
        Err(VcsError::Git(_))
    ));
    assert!(matches!(
        git.path_exists_at(flag, Path::new("Cargo.toml")),
        Err(VcsError::Git(_))
    ));
    assert!(matches!(
        git.files_containing_at(flag, &["x"], &[]),
        Err(VcsError::Git(_))
    ));
    assert!(matches!(git.export_tree(flag, Path::new(".")), Err(VcsError::Git(_))));
    assert!(matches!(git.merge_base(flag, "HEAD"), Err(VcsError::Git(_))));
    assert!(matches!(git.merge_base("HEAD", "-n"), Err(VcsError::Git(_))));
    assert!(matches!(git.commits_since(Some(flag), &[]), Err(VcsError::Git(_))));
    assert!(matches!(git.paths_differing_from(flag, &[]), Err(VcsError::Git(_))));
    assert!(matches!(
        git.staged_paths_differing_from("-R", &[]),
        Err(VcsError::Git(_))
    ));
}
