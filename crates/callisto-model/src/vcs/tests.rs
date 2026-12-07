//! `GitAccess` against real repositories through the system `git` binary.

use std::path::{Path, PathBuf};

use crate::vcs::{GitAccess, TagSignPolicy, VcsError};
use crate::{
    ApplyPermit, CommandError, CommandOutput, CommandRunner, CommitSha, ReleasePrCommitPlanV1, ReleasePrDecisionError,
    StagedChangeV1,
};

/// Runs real `git`, isolated from the developer's global and system config.
struct SystemGit;

impl CommandRunner for SystemGit {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        let output = hermetic(program)
            .args(args)
            .current_dir(cwd)
            .output()
            .map_err(|e| CommandError::Io {
                program: program.to_string(),
                message: e.to_string(),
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
        let mut command = hermetic(program);
        command.args(args).current_dir(cwd);
        output_with_stdin(command, program, stdin)
    }
}

/// Runs `command` with `stdin` written on its own thread, so a child that answers while it reads cannot deadlock.
pub(super) fn output_with_stdin(
    mut command: std::process::Command,
    program: &str,
    stdin: &[u8],
) -> Result<CommandOutput, CommandError> {
    use std::io::Write;
    use std::process::Stdio;
    let io = |error: std::io::Error| CommandError::Io {
        program: program.to_string(),
        message: error.to_string(),
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io)?;
    let mut input = child.stdin.take().expect("stdin was piped");
    let payload = stdin.to_vec();
    let writer = std::thread::spawn(move || input.write_all(&payload));
    let output = child.wait_with_output().map_err(io)?;
    writer.join().expect("the writer thread does not panic").map_err(io)?;
    Ok(CommandOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// A child that ignores global, system and command-line git config; the model crate cannot use the FSL fixtures helper.
pub(super) fn hermetic(program: &str) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_AUTHOR_NAME")
        .env_remove("GIT_AUTHOR_EMAIL")
        .env_remove("GIT_COMMITTER_NAME")
        .env_remove("GIT_COMMITTER_EMAIL")
        .env_remove("EMAIL");
    command
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = hermetic("git").args(args).current_dir(dir).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_repo(root: &Path) {
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "test@example.com"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["config", "tag.gpgsign", "false"]);
    // Background auto-gc/maintenance can race a test's own git operations.
    git(root, &["config", "gc.auto", "0"]);
    git(root, &["config", "maintenance.auto", "false"]);
}

fn commit_file(root: &Path, path: &str, contents: &[u8], message: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", message]);
}

fn head(root: &Path) -> CommitSha {
    CommitSha::parse(&git(root, &["rev-parse", "HEAD"])).unwrap()
}

fn summaries(root: &Path, since: Option<&str>, paths: &[&str]) -> Vec<String> {
    let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    GitAccess::new(root, &SystemGit)
        .commits_since(since, &[&paths])
        .unwrap()
        .remove(0)
        .into_iter()
        .map(|c| c.summary)
        .collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn commits_since_filters_by_changed_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "crates/pkg-a/file.txt", b"a\n", "feat: add pkg-a");
    commit_file(root, "crates/pkg-b/file.txt", b"b\n", "feat: add pkg-b");
    commit_file(root, "crates/pkg-a/file.txt", b"a2\n", "fix: tweak pkg-a");

    assert_eq!(
        summaries(root, None, &["crates/pkg-a"]),
        ["fix: tweak pkg-a", "feat: add pkg-a"]
    );
    assert!(summaries(root, None, &["crates/pkg-c"]).is_empty());
    assert_eq!(summaries(root, None, &[]).len(), 3);
}

/// `"."` is the pathspec a root-level manifest gets; it must match root files.
#[test]
fn commits_since_root_pathspec_matches_root_level_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "Cargo.toml", b"[package]\n", "chore: add package");
    commit_file(
        root,
        "Cargo.toml",
        b"[package]\nname = \"p\"\n",
        "feat: add a new feature",
    );

    assert_eq!(
        summaries(root, None, &["."]),
        ["feat: add a new feature", "chore: add package"]
    );
}

#[test]
fn commits_since_bound_is_exclusive() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: c1");
    let since = head(root);
    commit_file(root, "a.txt", b"2\n", "feat: c2");
    commit_file(root, "a.txt", b"3\n", "feat: c3");

    assert_eq!(
        summaries(root, Some(since.as_str()), &["a.txt"]),
        ["feat: c3", "feat: c2"]
    );
}

#[test]
fn commits_since_unresolvable_bound_is_ref_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: c1");

    let result = GitAccess::new(root, &SystemGit).commits_since(Some("refs/tags/missing"), &[&[]]);

    assert!(
        matches!(result, Err(VcsError::RefNotFound { ref ref_name }) if ref_name == "refs/tags/missing"),
        "got {result:?}"
    );
}

#[test]
fn commits_since_a_repository_with_no_commits_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);

    assert!(summaries(root, None, &[]).is_empty());
}

#[test]
fn commits_since_a_missing_head_object_fails_naming_git_log() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: c1");
    let sha = head(root);
    let object = root
        .join(".git/objects")
        .join(&sha.as_str()[..2])
        .join(&sha.as_str()[2..]);
    std::fs::remove_file(&object).unwrap();

    let result = GitAccess::new(root, &SystemGit).commits_since(None, &[&[]]);

    assert!(
        matches!(&result, Err(VcsError::Git(message)) if message.contains("`git log` failed")),
        "got {result:?}"
    );
}

/// Merge commits are excluded; commits on both sides of the merge are kept.
#[test]
fn commits_since_excludes_merge_commits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"a\n", "feat: c1 on main");
    git(root, &["checkout", "-q", "-b", "feature"]);
    commit_file(root, "b.txt", b"b\n", "feat: c2 on feature");
    git(root, &["checkout", "-q", "main"]);
    commit_file(root, "c.txt", b"c\n", "feat: c3 on main");
    git(root, &["merge", "--no-ff", "-q", "-m", "merge: feature", "feature"]);

    assert_eq!(
        sorted(summaries(root, None, &[])),
        ["feat: c1 on main", "feat: c2 on feature", "feat: c3 on main"]
    );
}

/// A branch forked before the `since` tag and merged after it contributes
/// its commits: `since..HEAD` excludes only what the tag can reach.
///
/// ```text
/// A - B - S(v1) - C - M
///      \             /
///       D --------- E
/// ```
#[test]
fn commits_since_includes_branch_forked_before_the_bound() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "base.txt", b"a\n", "feat: A");
    commit_file(root, "b.txt", b"b\n", "feat: B");
    let b = head(root);
    commit_file(root, "s.txt", b"s\n", "chore: S release");
    git(root, &["tag", "-a", "-m", "v1", "v1"]);
    git(root, &["checkout", "-q", "-b", "feat", b.as_str()]);
    commit_file(root, "d.txt", b"d\n", "feat: D");
    commit_file(root, "e.txt", b"e\n", "feat: E");
    git(root, &["checkout", "-q", "main"]);
    commit_file(root, "c.txt", b"c\n", "feat: C");
    git(root, &["merge", "--no-ff", "-q", "-m", "merge: feat", "feat"]);

    assert_eq!(
        sorted(summaries(root, Some("refs/tags/v1"), &[])),
        ["feat: C", "feat: D", "feat: E"]
    );
}

/// `--full-history`: a side-branch commit touching the path counts even when
/// the merge discarded its change. Default `git log` history simplification
/// would drop it, since the merge is TREESAME to its first parent.
#[test]
fn commits_since_keeps_commits_whose_change_a_merge_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "pkg-a/f.txt", b"a\n", "feat: a1");
    git(root, &["tag", "-a", "-m", "v1", "v1"]);
    git(root, &["checkout", "-q", "-b", "side"]);
    commit_file(root, "pkg-a/side.txt", b"s\n", "feat: side touches a");
    git(root, &["checkout", "-q", "main"]);
    commit_file(root, "pkg-b/g.txt", b"b\n", "fix: b");
    git(root, &["merge", "-q", "-s", "ours", "-m", "merge: ours", "side"]);

    assert_eq!(
        summaries(root, Some("refs/tags/v1"), &["pkg-a"]),
        ["feat: side touches a"]
    );
}

/// One walk answers every path set as if each were asked alone: a path selects itself and what is below it, never a
/// sibling sharing its prefix, whatever the repository's diff config or where the workspace sits in it.
#[test]
fn commits_since_answers_each_path_set_as_if_asked_alone() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    git(repo, &["config", "log.showRoot", "false"]);
    git(repo, &["config", "diff.renames", "copies"]);
    git(repo, &["config", "diff.relative", "false"]);
    commit_file(repo, "ws/a/x", b"1\n", "feat: a");
    commit_file(repo, "outside.txt", b"1\n", "chore: outside");
    commit_file(repo, "ws/ab/x", b"1\n", "fix: ab");
    git(repo, &["mv", "ws/a/x", "ws/ab/y"]);
    git(repo, &["commit", "-q", "-m", "refactor: move a into ab"]);
    commit_file(repo, "ws/a/n/y", b"1\n", "fix: nested");
    git(repo, &["commit", "-q", "--allow-empty", "-m", "chore: empty"]);
    let root = repo.join("ws");

    let sets = [
        vec![PathBuf::from("a")],
        vec![PathBuf::from("ab")],
        vec![PathBuf::from(".")],
        vec![],
    ];
    let set_refs: Vec<&[PathBuf]> = sets.iter().map(Vec::as_slice).collect();
    let batch = GitAccess::new(&root, &SystemGit)
        .commits_since(None, &set_refs)
        .unwrap();

    let names = |commits: &[crate::vcs::GitCommit]| commits.iter().map(|c| c.summary.clone()).collect::<Vec<_>>();
    for (set, commits) in sets.iter().zip(&batch) {
        let pathspecs: Vec<String> = set.iter().map(|p| format!(":(literal){}", p.display())).collect();
        let mut args = vec!["log", "--no-merges", "--full-history", "--format=%s", "--"];
        args.extend(pathspecs.iter().map(String::as_str));
        let native = git(&root, &args);
        assert_eq!(names(commits), native.lines().collect::<Vec<_>>(), "path set {set:?}");
    }
    assert_eq!(names(&batch[0]), ["fix: nested", "refactor: move a into ab", "feat: a"]);
    assert_eq!(names(&batch[1]), ["refactor: move a into ab", "fix: ab"]);
    assert_eq!(batch[3].len(), 6);
}

/// No rename detection: moving a file out of a path touches that path.
#[test]
fn commits_since_counts_a_rename_out_of_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "crates/pkg-a/file.txt", b"a\n", "feat: add pkg-a");
    std::fs::create_dir_all(root.join("crates/pkg-b")).unwrap();
    git(root, &["mv", "crates/pkg-a/file.txt", "crates/pkg-b/file.txt"]);
    git(root, &["commit", "-q", "-m", "refactor: move out of pkg-a"]);

    assert_eq!(
        summaries(root, None, &["crates/pkg-a"]),
        ["refactor: move out of pkg-a", "feat: add pkg-a"]
    );
    assert_eq!(
        summaries(root, None, &["crates/pkg-b"]),
        ["refactor: move out of pkg-a"]
    );
}

#[test]
fn commits_since_detects_binary_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "crates/pkg-a/keep.txt", b"seed\n", "feat: seed");
    commit_file(
        root,
        "crates/pkg-a/blob.bin",
        &[0x00, 0xFF, 0xFE, 0x89, 0x50, 0x00, 0xC0, 0xC1],
        "feat: add binary blob",
    );

    assert_eq!(
        summaries(root, None, &["crates/pkg-a"]),
        ["feat: add binary blob", "feat: seed"]
    );
}

#[test]
fn commits_since_normalizes_crlf_messages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    std::fs::write(root.join("a.txt"), "x\n").unwrap();
    std::fs::write(root.join("msg"), "fix: CRLF summary\r\n\r\nBody line.\r\nSecond.\r\n").unwrap();
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-q", "-F", "msg"]);

    let commits = GitAccess::new(root, &SystemGit)
        .commits_since(None, &[&[]])
        .unwrap()
        .remove(0);

    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].summary, "fix: CRLF summary");
    assert_eq!(commits[0].body.as_deref(), Some("Body line.\nSecond."));
}

#[test]
fn commits_since_reads_a_detached_head() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: first");
    let first = head(root);
    commit_file(root, "b.txt", b"2\n", "feat: second");
    git(root, &["checkout", "-q", first.as_str()]);

    assert_eq!(summaries(root, None, &[]), ["feat: first"]);
}

#[test]
fn resolve_commit_peels_tags_and_misses_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: first");
    git(root, &["tag", "-a", "-m", "release", "v1.0.0"]);
    let git_access = GitAccess::new(root, &SystemGit);

    assert_eq!(git_access.resolve_commit("v1.0.0").unwrap(), Some(head(root)));
    assert_eq!(git_access.resolve_commit("missing").unwrap(), None);
    assert_eq!(git_access.head_sha().unwrap(), head(root));
}

#[test]
fn list_tags_filters_with_globset() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: first");
    git(root, &["tag", "pkg-a@1.0.0"]);
    git(root, &["tag", "pkg-ab@1.0.0"]);
    let git_access = GitAccess::new(root, &SystemGit);

    let tags: Vec<String> = git_access
        .list_tags(Some("pkg-a@*"))
        .unwrap()
        .into_iter()
        .map(|t| t.as_str().to_string())
        .collect();
    assert_eq!(tags, ["pkg-a@1.0.0"]);
    assert!(matches!(
        git_access.list_tags(Some("pkg-a@{malformed")),
        Err(VcsError::InvalidGlob { .. })
    ));
}

fn tag_object(root: &Path, name: &str) -> String {
    git(root, &["cat-file", "-p", name])
}

#[test]
fn annotated_tag_records_the_configured_tagger() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: first");

    GitAccess::new(root, &SystemGit)
        .create_tag(
            "v9.9.9",
            &head(root),
            Some("release"),
            TagSignPolicy::ForceUnsigned,
            &ApplyPermit::force_for_tests(),
        )
        .unwrap();

    assert!(tag_object(root, "v9.9.9").contains("\ntagger Test <test@example.com> "));
}

/// A release runner's checkout may configure no identity; the tag must still
/// carry a tagger (GitHub rejects taggerless tag objects).
#[test]
fn annotated_tag_falls_back_to_the_target_committer_without_an_identity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: first");
    git(root, &["config", "--unset", "user.email"]);
    git(root, &["config", "--unset", "user.name"]);
    git(root, &["config", "user.useConfigOnly", "true"]);

    GitAccess::new(root, &SystemGit)
        .create_tag(
            "v9.9.10",
            &head(root),
            Some("release"),
            TagSignPolicy::ForceUnsigned,
            &ApplyPermit::force_for_tests(),
        )
        .unwrap();

    assert!(tag_object(root, "v9.9.10").contains("\ntagger Test <test@example.com> "));
}

#[test]
fn staged_changes_since_resolves_paths_from_a_subdirectory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "crates/pkg-a/keep.txt", b"seed\n", "feat: seed");
    let base = head(root);
    std::fs::write(root.join("crates/pkg-a/new.txt"), b"added\n").unwrap();
    git(root, &["add", "crates/pkg-a/new.txt"]);

    // Rooted at a subdirectory of the checkout, not its toplevel.
    let changes = GitAccess::new(root.join("crates/pkg-a"), &SystemGit)
        .staged_changes_since(&base)
        .unwrap();

    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "crates/pkg-a/new.txt");
    assert_eq!(changes[0].contents.as_deref(), Some(b"added\n".as_slice()));
}

/// A worktree file edited after `git add` differs from what is staged; reading it must fail, not
/// silently emit the wrong (unstaged) bytes as staged content.
#[test]
fn staged_changes_since_rejects_worktree_content_edited_after_staging() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"seed\n", "feat: seed");
    let base = head(root);
    std::fs::write(root.join("a.txt"), b"staged\n").unwrap();
    git(root, &["add", "a.txt"]);
    std::fs::write(root.join("a.txt"), b"edited-after-add\n").unwrap();

    let result = GitAccess::new(root, &SystemGit).staged_changes_since(&base);

    assert!(
        matches!(result, Err(VcsError::StagedContentMismatch { ref path, .. }) if path == "a.txt"),
        "got {result:?}"
    );
}

fn commit_plan(
    base: &CommitSha,
    changes: Vec<StagedChangeV1>,
) -> Result<ReleasePrCommitPlanV1, ReleasePrDecisionError> {
    ReleasePrCommitPlanV1::from_changes(base.clone(), "chore: release".to_string(), changes)
}

#[cfg(unix)]
#[test]
fn staged_symlink_is_refused_before_its_content_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"seed\n", "feat: seed");
    let base = head(root);
    std::os::unix::fs::symlink("a.txt", root.join("link")).unwrap();
    git(root, &["add", "link"]);

    let changes = GitAccess::new(root, &SystemGit).staged_changes_since(&base).unwrap();

    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].contents, None);
    assert!(
        matches!(
            commit_plan(&base, changes),
            Err(ReleasePrDecisionError::UnsupportedFileMode { mode: 0o120000, .. })
        ),
        "a staged symlink must be refused by mode"
    );
}

#[test]
fn staged_submodule_is_refused_before_its_content_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"seed\n", "feat: seed");
    let base = head(root);
    let cacheinfo = format!("160000,{},sub", base.as_str());
    git(root, &["update-index", "--add", "--cacheinfo", &cacheinfo]);

    let changes = GitAccess::new(root, &SystemGit).staged_changes_since(&base).unwrap();

    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].contents, None);
    assert!(
        matches!(
            commit_plan(&base, changes),
            Err(ReleasePrDecisionError::UnsupportedFileMode { mode: 0o160000, .. })
        ),
        "a staged submodule must be refused by mode"
    );
}

/// With `core.autocrlf` the index holds the LF-normalized blob while the worktree bytes sent are CRLF, so a hash
/// that applies filters would pass a payload that does not match what is staged.
#[test]
fn staged_content_changed_by_a_clean_filter_is_a_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"seed\n", "feat: seed");
    let base = head(root);
    git(root, &["config", "core.autocrlf", "true"]);
    std::fs::write(root.join("crlf.txt"), b"one\r\ntwo\r\n").unwrap();
    git(root, &["add", "crlf.txt"]);

    let result = GitAccess::new(root, &SystemGit).staged_changes_since(&base);

    assert!(
        matches!(result, Err(VcsError::StagedContentMismatch { ref path, .. }) if path == "crlf.txt"),
        "got {result:?}"
    );
}

#[test]
fn create_tag_refuses_an_existing_tag() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a.txt", b"1\n", "feat: first");
    git(root, &["tag", "dup"]);

    let result = GitAccess::new(root, &SystemGit).create_tag(
        "dup",
        &head(root),
        Some("again"),
        TagSignPolicy::ForceUnsigned,
        &ApplyPermit::force_for_tests(),
    );

    assert!(matches!(result, Err(VcsError::Git(_))), "got {result:?}");
}

#[test]
fn a_directory_named_with_a_glob_selects_only_its_own_history() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "packages/odd*/a.txt", b"1\n", "feat: odd");
    commit_file(root, "packages/odd-other/a.txt", b"1\n", "fix: sibling");
    let git = GitAccess::new(root, &SystemGit);

    assert_eq!(summaries(root, None, &["packages/odd*"]), ["feat: odd"]);
    let touching = git
        .first_parent_commits_touching(&[PathBuf::from("packages/odd*")])
        .unwrap();
    assert_eq!(touching.len(), 1);
    commit_file(root, "packages/odd-other/b.txt", b"1\n", "feat: sibling adds");
    assert_eq!(
        git.commit_adding(Path::new("packages/odd*/a.txt")).unwrap(),
        Some(touching[0].clone())
    );
    assert_eq!(git.commit_adding(Path::new("packages/odd*/b.txt")).unwrap(), None);
}

#[test]
fn commits_since_keeps_a_body_holding_framing_characters() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    std::fs::write(root.join("a.txt"), "x\n").unwrap();
    std::fs::write(
        root.join("msg"),
        "fix: odd body\n\nrecord \u{1e} unit \u{1f} start \u{1} end\n",
    )
    .unwrap();
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-q", "-F", "msg"]);
    commit_file(root, "b.txt", b"2\n", "feat: next");

    let commits = GitAccess::new(root, &SystemGit)
        .commits_since(None, &[&[]])
        .unwrap()
        .remove(0);

    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].summary, "feat: next");
    assert_eq!(commits[1].summary, "fix: odd body");
    assert_eq!(
        commits[1].body.as_deref(),
        Some("record \u{1e} unit \u{1f} start \u{1} end")
    );
}

#[test]
fn checkpoint_listings_name_files_by_their_own_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "say \"hi\"/Cargo.toml", b"1\n", "feat: quoted");
    commit_file(root, ".changeset/tab\there.md", b"1\n", "feat: changeset");
    std::fs::write(root.join("untracked \"x\".txt"), "x\n").unwrap();
    let git = GitAccess::new(root, &SystemGit);

    assert_eq!(
        git.files_at("HEAD", Path::new(".changeset")).unwrap(),
        [PathBuf::from(".changeset/tab\there.md")]
    );
    let named = git.files_named("HEAD", &["Cargo.toml", "untracked \"x\".txt"]).unwrap();
    assert_eq!(
        named.into_iter().collect::<Vec<_>>(),
        [
            PathBuf::from("say \"hi\"/Cargo.toml"),
            PathBuf::from("untracked \"x\".txt")
        ]
    );
}

#[test]
fn commits_since_reads_a_commit_with_an_empty_message() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    std::fs::write(root.join("a.txt"), "x\n").unwrap();
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-q", "--allow-empty-message", "-m", ""]);

    let commits = GitAccess::new(root, &SystemGit)
        .commits_since(None, &[&[]])
        .unwrap()
        .remove(0);

    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].summary, "");
    assert_eq!(commits[0].body, None);
}

#[test]
fn a_workspace_prefix_keeps_its_leading_and_trailing_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "  release-work /a.txt", b"1\n", "feat: first");

    let prefix = GitAccess::new(root.join("  release-work "), &SystemGit)
        .root_prefix()
        .unwrap();

    assert_eq!(prefix, PathBuf::from("  release-work /"));
}

#[test]
fn files_containing_at_names_files_relative_to_the_workspace_whatever_the_grep_config() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "ws/pkg/package.json", b"{\"name\": \"Foo\"}", "add");
    git(root, &["config", "grep.fullName", "true"]);
    git(root, &["config", "color.grep", "always"]);
    let found = GitAccess::new(root.join("ws"), &SystemGit)
        .files_containing_at("HEAD", &["foo"], &[crate::vcs::Pathspec::literal(Path::new("pkg"))])
        .unwrap();
    assert_eq!(found, vec![PathBuf::from("pkg/package.json")]);
}

/// Needles reach git on stdin, so thousands fit, and one no line can hold leaves the others searched.
#[test]
fn files_containing_at_searches_any_number_of_needles_and_skips_those_no_line_holds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_file(root, "a/Cargo.toml", b"[package]\nname = \"alpha\"\n", "add a");
    commit_file(root, "b/Cargo.toml", b"[package]\nname = \"beta\"\n", "add b");
    let removed: Vec<String> = (0..8_831)
        .map(|i| format!("removed-{i:07}-{}", "a".repeat(170)))
        .collect();
    let mut needles: Vec<&str> = removed.iter().map(String::as_str).collect();
    needles.extend(["nul\0byte", "line\nbreak", "", "BETA"]);
    let git = GitAccess::new(root.to_path_buf(), &SystemGit);
    let manifests = [crate::vcs::Pathspec::named_anywhere("Cargo.toml")];
    assert_eq!(
        git.files_containing_at("HEAD", &needles, &manifests).unwrap(),
        [PathBuf::from("b/Cargo.toml")]
    );
    // Nothing left to search starts no git, so even a revision that does not exist is no error.
    assert!(git
        .files_containing_at("no-such-ref", &["", "nul\0byte"], &manifests)
        .unwrap()
        .is_empty());
}
