//! Git access by shelling the real `git` binary through a
//! [`crate::CommandRunner`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::release_pr::REGULAR_FILE_MODE;
use crate::{
    ApplyPermit, CommandError, CommandOutput, CommandRunner, CommitSha, StagedChangeKindV1, StagedChangeV1, TagName,
};

use crate::vcs::batch::{parse_batch_blobs, BatchBlob, BatchBlobError};
use crate::vcs::{check_ignore_arg, GitCommit, GitStdout, LogEntry, Pathspec, TagSignPolicy, VcsError};

/// Every Git read and write callisto performs, each one `git` subprocess
/// run in `root` through a [`CommandRunner`].
pub struct GitAccess<'r> {
    runner: &'r dyn CommandRunner,
    root: PathBuf,
}

/// A first-parent commit subject and the paths it added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstParentAddition {
    pub subject: String,
    pub files: Vec<PathBuf>,
}

/// Shared commit list returned by [`GitAccess::commits_since_many`], with per-ref index lists into [`Self::commits`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchCommitHistory {
    pub commits: Vec<GitCommit>,
    pub per_ref: Vec<Vec<usize>>,
}

/// The first-parent commits that changed each of a set of paths, from one `git log`.
#[derive(Debug, Default)]
pub struct FirstParentTouches {
    /// Every commit that changed any of the paths, newest first.
    commits: Vec<String>,
    /// For each path, the positions in `commits` of the commits that changed it, ascending.
    by_path: std::collections::BTreeMap<PathBuf, Vec<usize>>,
}

impl FirstParentTouches {
    /// The commits that changed any of `paths`, newest first.
    pub fn touching(&self, paths: &[PathBuf]) -> Vec<&str> {
        let positions: std::collections::BTreeSet<usize> = paths
            .iter()
            .filter_map(|path| self.by_path.get(path))
            .flatten()
            .copied()
            .collect();
        positions
            .into_iter()
            .map(|index| self.commits[index].as_str())
            .collect()
    }
}

/// Fresh Git checkout facts used to bind a durable release intent to the
/// exact repository it was validated against.
///
/// This is intentionally evidence, not a lossy `bool`: consumers must retain
/// the canonical root and complete `HEAD` they compare to source identity.
/// Its fields are private so only the VCS observation path can construct it.
#[derive(Debug, PartialEq, Eq)]
pub struct GitCommitTrustEvidence {
    canonical_root: PathBuf,
    head: CommitSha,
    head_disposition: GitHeadDisposition,
}

impl GitCommitTrustEvidence {
    pub(crate) fn new(canonical_root: PathBuf, head: CommitSha, head_disposition: GitHeadDisposition) -> Self {
        Self {
            canonical_root,
            head,
            head_disposition,
        }
    }

    pub fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }

    pub fn head(&self) -> &CommitSha {
        &self.head
    }

    pub fn head_disposition(&self) -> GitHeadDisposition {
        self.head_disposition
    }
}

/// Whether `HEAD` was attached to a symbolic reference when it was observed.
/// A detached checkout is valid when its full [`CommitSha`] matches the
/// release intent's source identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitHeadDisposition {
    Attached,
    Detached,
}

impl<'r> GitAccess<'r> {
    pub fn new(root: impl Into<PathBuf>, runner: &'r dyn CommandRunner) -> Self {
        GitAccess {
            runner,
            root: root.into(),
        }
    }

    /// Every staged (index) change relative to `base`, resolved from the repository's toplevel rather than
    /// `self.root` so this works from any subdirectory. Worktree bytes are read directly (for CRLF/binary
    /// fidelity) and verified against the index blob sha; a mismatch fails loudly instead of returning stale bytes.
    pub fn staged_changes_since(&self, base: &CommitSha) -> Result<Vec<StagedChangeV1>, VcsError> {
        let root = self.repo_root()?;

        // Quiet for the same reason: a failure is returned below with git's message.
        let output = self.runner.run_quiet(
            "git",
            &[
                "diff",
                "--cached",
                "--raw",
                "-z",
                "--no-renames",
                "--no-abbrev",
                base.as_str(),
            ],
            &root,
            crate::LOCAL_GIT_TIMEOUT,
        )?;
        let output = GitStdout::of(output).map_err(|output| {
            VcsError::Git(format!(
                "`git diff --cached --raw` against `{}` failed: {}",
                base.as_str(),
                output.redacted_stderr()
            ))
        })?;

        let entries = parse_raw_diff_z(&output)?;
        let mut to_verify: Vec<(&str, &str)> = Vec::new();
        let mut changes = Vec::with_capacity(entries.len());
        for entry in entries {
            let kind = staged_change_kind(entry.status);
            let contents = match kind {
                // Any other mode gets no contents so the commit plan rejects it before a symlink or submodule is read.
                StagedChangeKindV1::Added | StagedChangeKindV1::Modified
                    if entry.new_mode == Some(REGULAR_FILE_MODE) =>
                {
                    let bytes = std::fs::read(root.join(&entry.path)).map_err(|error| {
                        VcsError::Git(format!("could not read staged file `{}`: {error}", entry.path))
                    })?;
                    Some(bytes)
                }
                _ => None,
            };
            changes.push((
                StagedChangeV1 {
                    path: entry.path,
                    kind,
                    new_mode: entry.new_mode,
                    contents,
                },
                entry.new_sha,
            ));
        }
        for (change, expected_sha) in &changes {
            if change.contents.is_some() {
                to_verify.push((change.path.as_str(), expected_sha.as_str()));
            }
        }
        self.verify_staged_blobs(&root, &to_verify)?;
        Ok(changes.into_iter().map(|(change, _)| change).collect())
    }

    /// Resolves the repository's toplevel directory, whether `self.root` is that toplevel or a subdirectory.
    fn repo_root(&self) -> Result<PathBuf, VcsError> {
        self.resolved_toplevel(&format!("in `{}`", self.root.display()))
    }

    /// The repository's toplevel directory, via `git rev-parse --show-toplevel` -- honors
    /// `GIT_DIR`/`GIT_WORK_TREE`/`GIT_CEILING_DIRECTORIES` the way `git` itself does, unlike a
    /// hand-rolled walk up the filesystem looking for a `.git` entry.
    pub fn toplevel(&self) -> Result<PathBuf, VcsError> {
        self.repo_root()
    }

    /// The `git rev-parse --show-toplevel` resolution shared by every caller; `context` names the caller on failure.
    fn resolved_toplevel(&self, context: &str) -> Result<PathBuf, VcsError> {
        // Quiet: the failure is returned below with git's message, so echoing it as well prints it twice.
        let output = self.runner.run_quiet(
            "git",
            &["rev-parse", "--show-toplevel"],
            &self.root,
            crate::LOCAL_GIT_TIMEOUT,
        )?;
        let output = GitStdout::of(output).map_err(|output| {
            VcsError::Git(format!(
                "could not determine the Git repository root {context}: {}",
                output.redacted_stderr()
            ))
        })?;
        canonical_git_root(&output.path())
    }

    /// Confirms the worktree bytes just read for each `(path, expected_sha)` hash to the blob sha staged in the index,
    /// using one `git hash-object --no-filters --stdin-paths` process for normal paths and falling back per path when a
    /// path contains a newline or leading quote that `--stdin-paths` cannot carry literally.
    fn verify_staged_blobs(&self, root: &Path, items: &[(&str, &str)]) -> Result<(), VcsError> {
        if items.is_empty() {
            return Ok(());
        }
        let mut batchable = Vec::with_capacity(items.len());
        for &(path, expected_sha) in items {
            if is_stdin_path_safe(path) {
                batchable.push((path, expected_sha));
            } else {
                self.verify_staged_blob(root, path, expected_sha)?;
            }
        }
        if batchable.is_empty() {
            return Ok(());
        }
        let mut stdin = String::new();
        for &(path, _) in &batchable {
            stdin.push_str(path);
            stdin.push('\n');
        }
        let output = self.runner.run_with_stdin(
            "git",
            &["hash-object", "--no-filters", "--stdin-paths"],
            root,
            stdin.as_bytes(),
        )?;
        let output = GitStdout::of(output).map_err(|output| {
            VcsError::Git(format!(
                "`git hash-object --stdin-paths` failed in `{}`: {}",
                root.display(),
                output.redacted_stderr()
            ))
        })?;
        let shas: Vec<&str> = output.lines().collect();
        if shas.len() != batchable.len() {
            return Err(VcsError::Git(format!(
                "`git hash-object --stdin-paths` returned {} hashes for {} paths in `{}`",
                shas.len(),
                batchable.len(),
                root.display()
            )));
        }
        for ((path, expected_sha), actual_sha) in batchable.into_iter().zip(shas) {
            if actual_sha.trim() != expected_sha {
                return Err(VcsError::StagedContentMismatch {
                    path: path.to_string(),
                    expected_sha: expected_sha.to_string(),
                });
            }
        }
        Ok(())
    }

    /// Confirms the worktree bytes just read for `path` hash to the same blob sha the index has staged, without
    /// round-tripping content through a lossy `String` capture. Filters are skipped so the hash covers the bytes
    /// that are sent, not their clean-filtered form.
    fn verify_staged_blob(&self, root: &Path, path: &str, expected_sha: &str) -> Result<(), VcsError> {
        let output = self
            .runner
            .run("git", &["hash-object", "--no-filters", "--", path], root)?;
        if !output.success() {
            return Err(VcsError::Git(format!(
                "`git hash-object` failed for `{path}` in `{}`: {}",
                root.display(),
                output.redacted_stderr()
            )));
        }
        let actual_sha = output.stdout_trimmed();
        if actual_sha != expected_sha {
            return Err(VcsError::StagedContentMismatch {
                path: path.to_string(),
                expected_sha: expected_sha.to_string(),
            });
        }
        Ok(())
    }

    /// The two repository-wide conditions release trust needs: the SHA-1 object format (E265) and the whole history
    /// (E266). Every release route checks them before it reads a commit, so none reports a lower-level git failure instead.
    pub fn require_trustable_repository(&self) -> Result<(), VcsError> {
        let object_format = self
            .runner
            .run("git", &["rev-parse", "--show-object-format"], &self.root)?;
        if !object_format.success() || object_format.stdout_trimmed() != "sha1" {
            return Err(VcsError::UnsupportedObjectFormat {
                found: object_format.stdout_trimmed().to_string(),
            });
        }
        if !self.has_full_history()? {
            return Err(VcsError::ShallowRepository);
        }
        Ok(())
    }

    /// Returns explicit, fresh Git trust evidence for a durable release.
    /// Errors omit raw stderr; ignored paths (build output) are allowed.
    pub fn observe_git_commit_trust(&self) -> Result<GitCommitTrustEvidence, VcsError> {
        let canonical_root = self.resolved_toplevel("for release trust")?;
        self.require_trustable_repository()?;

        let head = self
            .runner
            .run("git", &["rev-parse", "--verify", "HEAD^{commit}"], &self.root)?;
        if !head.success() {
            if self.head_is_unborn() {
                return Err(VcsError::NoCommits);
            }
            return Err(VcsError::Git(
                "could not resolve a commit for release trust".to_string(),
            ));
        }
        let head = CommitSha::parse(head.stdout_trimmed()).map_err(|error| VcsError::InvalidCommitSha {
            context: "for release trust".to_string(),
            message: error.to_string(),
        })?;

        let symbolic_head = self
            .runner
            .run("git", &["symbolic-ref", "--quiet", "HEAD"], &self.root)?;
        let head_disposition = match symbolic_head.exit_code {
            Some(0) => GitHeadDisposition::Attached,
            Some(1) => GitHeadDisposition::Detached,
            _ => {
                return Err(VcsError::Git(
                    "could not determine the symbolic HEAD state for release trust".to_string(),
                ))
            }
        };

        let status = self.runner.run(
            "git",
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            &self.root,
        )?;
        let Ok(status) = GitStdout::of(status) else {
            return Err(VcsError::Git(
                "could not inspect the worktree for release trust".to_string(),
            ));
        };
        check_release_worktree_status(&status)?;

        Ok(GitCommitTrustEvidence::new(canonical_root, head, head_disposition))
    }
}

/// One `git diff --raw -z` record, before Git's single-letter status is
/// mapped to a [`StagedChangeKindV1`] and file contents are read.
struct RawDiffEntry {
    path: String,
    /// The post-image Git file mode, or `None` for a pure deletion.
    new_mode: Option<u32>,
    /// The post-image blob sha staged for this path, verified against a worktree read in `verify_staged_blob`.
    new_sha: String,
    status: char,
}

/// Parses `git diff --raw -z --no-renames` output. Each record is two
/// `\0`-separated tokens: a `:<old-mode> <new-mode> <old-sha> <new-sha>
/// <status>` metadata line, then the path. `--no-renames` guarantees at
/// most one path per record (a rename or copy would otherwise emit two).
fn parse_raw_diff_z(raw: &GitStdout) -> Result<Vec<RawDiffEntry>, VcsError> {
    let mut entries = Vec::new();
    let mut tokens = raw.fields();
    while let Some(meta) = tokens.next() {
        let Some(meta) = meta.strip_prefix(':') else {
            return Err(VcsError::MalformedDiffOutput {
                detail: format!("unexpected token, expected a metadata line starting with `:`: {meta:?}"),
            });
        };
        let path = tokens.next().ok_or_else(|| VcsError::MalformedDiffOutput {
            detail: "truncated output: missing a path after its metadata line".to_string(),
        })?;
        let fields: Vec<&str> = meta.split(' ').collect();
        let [_old_mode, new_mode, _old_sha, new_sha, status_field] = fields.as_slice() else {
            return Err(VcsError::MalformedDiffOutput {
                detail: format!("malformed metadata line: {meta:?}"),
            });
        };
        let status = status_field
            .chars()
            .next()
            .ok_or_else(|| VcsError::MalformedDiffOutput {
                detail: format!("empty status in metadata line: {meta:?}"),
            })?;
        let new_mode = if status == 'D' {
            None
        } else {
            Some(
                u32::from_str_radix(new_mode, 8).map_err(|error| VcsError::MalformedDiffOutput {
                    detail: format!("invalid Git mode `{new_mode}`: {error}"),
                })?,
            )
        };
        entries.push(RawDiffEntry {
            path: path.to_string(),
            new_mode,
            new_sha: (*new_sha).to_string(),
            status,
        });
    }
    Ok(entries)
}

/// Maps a `git diff --raw` single-letter status to a [`StagedChangeKindV1`].
/// Any status this codebase does not have a named case for (Git's own docs
/// list `X` as "unknown") conservatively maps to `Unmerged`, which
/// [`crate::ReleasePrCommitPlanV1::from_changes`] always rejects --
/// safe by construction rather than by an exhaustive status list here.
fn staged_change_kind(status: char) -> StagedChangeKindV1 {
    match status {
        'A' => StagedChangeKindV1::Added,
        'M' => StagedChangeKindV1::Modified,
        'D' => StagedChangeKindV1::Deleted,
        'R' => StagedChangeKindV1::Renamed,
        'C' => StagedChangeKindV1::Copied,
        'T' => StagedChangeKindV1::TypeChanged,
        _ => StagedChangeKindV1::Unmerged,
    }
}

fn canonical_git_root(raw_root: &Path) -> Result<PathBuf, VcsError> {
    if raw_root.as_os_str().is_empty() {
        return Err(VcsError::InvalidRepositoryRoot {
            detail: "Git returned an empty repository root".to_string(),
        });
    }
    dunce::canonicalize(raw_root).map_err(|error| VcsError::InvalidRepositoryRoot {
        detail: format!("could not canonicalize `{}`: {error}", raw_root.display()),
    })
}

/// Ignored paths are build output and never block; tracked or untracked changes do.
fn check_release_worktree_status(status: &GitStdout) -> Result<(), VcsError> {
    match status.fields().next() {
        None => Ok(()),
        Some(record) => Err(VcsError::DirtyWorktree {
            path: record.get(3..).unwrap_or(record).to_string(),
        }),
    }
}

/// Rejects a revision starting with `-` so Git cannot interpret it as a CLI flag.
fn reject_flag_rev(rev: &str) -> Result<(), VcsError> {
    if rev.starts_with('-') {
        return Err(VcsError::Git(format!("git revision `{rev}` must not start with `-`")));
    }
    Ok(())
}

/// A Git probe that failed for a reason other than "the thing asked about is absent".
fn probe_failed(args: &[&str], root: &Path, output: &CommandOutput) -> VcsError {
    VcsError::Git(format!(
        "`git {}` failed in `{}`: {}",
        args.join(" "),
        root.display(),
        output.redacted_stderr()
    ))
}

impl GitAccess<'_> {
    /// Returns the commit SHA that `HEAD` currently resolves to.
    pub fn head_sha(&self) -> Result<CommitSha, VcsError> {
        let output = self.runner.run("git", &["rev-parse", "HEAD"], &self.root)?;
        if !output.success() {
            if self.head_is_unborn() {
                return Err(VcsError::NoCommits);
            }
            return Err(VcsError::Git(format!(
                "`git rev-parse HEAD` failed in `{}`: {}",
                self.root.display(),
                output.redacted_stderr()
            )));
        }
        let sha_str = output.stdout_trimmed();
        CommitSha::parse(sha_str).map_err(|e| VcsError::InvalidCommitSha {
            context: format!("in `git rev-parse HEAD` output `{sha_str}`"),
            message: e.to_string(),
        })
    }

    /// The committer time of `rev` in whole seconds since the epoch.
    pub fn commit_time(&self, rev: &str) -> Result<u64, VcsError> {
        reject_flag_rev(rev)?;
        let output = self.runner.run(
            "git",
            &["show", "-s", "--no-show-signature", "--format=%ct", rev],
            &self.root,
        )?;
        let stdout = output.stdout_trimmed();
        match stdout.parse::<u64>() {
            Ok(seconds) if output.success() => Ok(seconds),
            _ => Err(VcsError::Git(format!(
                "`git show -s --no-show-signature --format=%ct {rev}` failed in `{}`: {}",
                self.root.display(),
                output.redacted_stderr()
            ))),
        }
    }

    /// Whether `path` (relative to this root) exists in `rev`'s tree; a revision that does not resolve has no paths.
    pub fn path_exists_at(&self, rev: &str, path: &Path) -> Result<bool, VcsError> {
        reject_flag_rev(rev)?;
        let spec = format!("{rev}:./{}", path.display());
        let args = ["rev-parse", "--verify", "--quiet", &spec];
        let output = self.runner.run("git", &args, &self.root)?;
        if output.success() {
            return Ok(true);
        }
        if output.exit_code == Some(1) {
            return Ok(false);
        }
        Err(probe_failed(&args, &self.root, &output))
    }

    /// Files in `rev`'s tree matching one of `pathspecs` with a line containing any of `needles`, ignoring case, from
    /// one `git grep` that reads the needles on stdin, so their number is not bound by the argument list.
    ///
    /// git reads one needle per line and drops a trailing carriage return; a needle no line can hold (empty, or with a
    /// line break or NUL) matches nothing. No match is an empty list; a revision that cannot be searched is an error.
    pub fn files_containing_at(
        &self,
        rev: &str,
        needles: &[&str],
        pathspecs: &[Pathspec],
    ) -> Result<Vec<PathBuf>, VcsError> {
        reject_flag_rev(rev)?;
        let mut patterns = String::new();
        for needle in needles
            .iter()
            .filter(|needle| !needle.is_empty() && !needle.contains(['\n', '\0']))
        {
            patterns.push_str(needle);
            patterns.push('\n');
        }
        if patterns.is_empty() {
            return Ok(Vec::new());
        }
        // A user's `color.grep=always` would color the names, and `grep.fullName=true` make them repository-relative.
        let mut args = vec![
            "grep",
            "--no-color",
            "--no-full-name",
            "-l",
            "-z",
            "-F",
            "-i",
            "-f",
            "-",
            rev,
            "--",
        ];
        args.extend(pathspecs.iter().map(Pathspec::as_str));
        let output = self
            .runner
            .run_with_stdin("git", &args, &self.root, patterns.as_bytes())?;
        if output.exit_code == Some(1) {
            return Ok(Vec::new());
        }
        let output = GitStdout::of(output).map_err(|output| probe_failed(&args, &self.root, &output))?;
        let prefix = format!("{rev}:");
        Ok(output
            .fields()
            .filter_map(|entry| entry.strip_prefix(&prefix))
            .map(PathBuf::from)
            .collect())
    }

    /// The text of `path` (relative to this root) in `rev`'s tree, decoded lossily; fails if absent.
    pub fn show_at(&self, rev: &str, path: &Path) -> Result<String, VcsError> {
        reject_flag_rev(rev)?;
        let spec = format!("{rev}:./{}", path.display());
        let args = ["show", &spec];
        let output = GitStdout::of(
            self.runner
                .run_with_timeout("git", &args, &self.root, crate::LOCAL_GIT_TIMEOUT)?,
        )
        .map_err(|output| probe_failed(&args, &self.root, &output))?;
        Ok(output.into_text())
    }

    /// The text of `path` (relative to this root) in `rev`'s tree, decoded lossily; `None` when it is absent.
    pub fn read_at(&self, rev: &str, path: &Path) -> Result<Option<String>, VcsError> {
        if !self.path_exists_at(rev, path)? {
            return Ok(None);
        }
        self.show_at(rev, path).map(Some)
    }

    /// The text of `path` (relative to this root) staged in the index; `None` when it is absent.
    pub fn read_index(&self, path: &Path) -> Result<Option<String>, VcsError> {
        self.read_at("", path)
    }

    /// Direct entry names inside `dir` (relative to this root) in `rev`'s tree; empty when `dir` is absent.
    pub fn tree_entry_names(&self, rev: &str, dir: &Path) -> Result<Vec<String>, VcsError> {
        if !self.path_exists_at(rev, dir)? {
            return Ok(Vec::new());
        }
        let spec = format!("{rev}:./{}", dir.display());
        let args = ["ls-tree", "-z", "--name-only", &spec];
        let output = GitStdout::of(self.runner.run("git", &args, &self.root)?)
            .map_err(|output| probe_failed(&args, &self.root, &output))?;
        Ok(output.fields().map(str::to_owned).collect())
    }

    /// Writes `rev`'s tree into the empty directory `dest` through a temporary index, with the committed attributes'
    /// filters applied, so neither the user's index nor their working tree is touched.
    pub fn export_tree(&self, rev: &str, dest: &Path) -> Result<(), VcsError> {
        reject_flag_rev(rev)?;
        let scratch = tempfile::tempdir().map_err(|error| VcsError::Git(format!("temporary index: {error}")))?;
        let index = scratch.path().join("index");
        let env = [("GIT_INDEX_FILE", &*index.to_string_lossy())];
        let prefix = format!("--prefix={}/", dest.display());
        for args in [&["read-tree", rev][..], &["checkout-index", "--all", &prefix]] {
            let output = self.runner.run_with_env("git", args, &self.root, &env)?;
            if !output.success() {
                return Err(probe_failed(args, &self.root, &output));
            }
        }
        Ok(())
    }

    /// The most recent commit that added `path`, if it is committed.
    pub fn commit_adding(&self, path: &Path) -> Result<Option<String>, VcsError> {
        // A repository with no commits has no history to search; `git log` would fail there.
        if self.resolve_commit("HEAD")?.is_none() {
            return Ok(None);
        }
        let path = Pathspec::literal(path);
        let args = [
            "log",
            "--no-show-signature",
            "--no-follow",
            "--root",
            "--diff-filter=A",
            "--format=%H",
            "-1",
            "--",
            path.as_str(),
        ];
        let output = self.runner.run("git", &args, &self.root)?;
        if !output.success() {
            return Err(probe_failed(&args, &self.root, &output));
        }
        let sha = output.stdout_trimmed();
        Ok((!sha.is_empty()).then(|| sha.to_string()))
    }

    /// The commits on HEAD's first-parent line that changed `pathspecs`, newest first. A merge commit counts when
    /// it changes them relative to its first parent, so a squash or merge landing a release is one entry.
    pub fn first_parent_commits_touching(&self, pathspecs: &[PathBuf]) -> Result<Vec<String>, VcsError> {
        let mut args: Vec<String> = [
            "log",
            "--no-show-signature",
            "--no-follow",
            "--first-parent",
            "--format=%H",
            "--",
        ]
        .map(str::to_owned)
        .into();
        args.extend(pathspecs.iter().map(|path| Pathspec::literal(path).as_str().to_owned()));
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = GitStdout::of(self.runner.run("git", &arg_refs, &self.root)?)
            .map_err(|output| probe_failed(&arg_refs, &self.root, &output))?;
        Ok(output.lines().map(str::to_owned).collect())
    }

    /// [`Self::first_parent_commits_touching`] for many paths in one `git log`, so each path's commits cost no process
    /// of their own.
    pub fn first_parent_commits_by_path(&self, paths: &[PathBuf]) -> Result<FirstParentTouches, VcsError> {
        let mut touches = FirstParentTouches::default();
        if paths.is_empty() {
            return Ok(touches);
        }
        // `-z` frames entries with NUL. The flags and scoped config pin the read against user config; Git < 2.31 ignores
        // `log.diffMerges` and `-m` alone does the same there.
        let mut args: Vec<String> = [
            "-c",
            "log.diffMerges=first-parent",
            "log",
            "--no-show-signature",
            "--no-follow",
            "--no-renames",
            "--first-parent",
            "-m",
            "--root",
            "-z",
            "--name-only",
            "--relative",
            &LogEntry::format("%H"),
            "--",
        ]
        .map(str::to_owned)
        .into();
        args.extend(paths.iter().map(|path| Pathspec::literal(path).as_str().to_owned()));
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = self.runner.run("git", &arg_refs, &self.root)?;
        let output = GitStdout::of(output).map_err(|output| probe_failed(&arg_refs, &self.root, &output))?;
        for entry in output.log_entries()? {
            let index = touches.commits.len();
            touches.commits.push(entry.header.to_owned());
            for file in entry.files {
                touches.by_path.entry(PathBuf::from(file)).or_default().push(index);
            }
        }
        Ok(touches)
    }

    /// Whether the repository holds its whole history. A shallow clone does not, and a failing answer is not "yes".
    pub fn has_full_history(&self) -> Result<bool, VcsError> {
        let shallow = self
            .runner
            .run("git", &["rev-parse", "--is-shallow-repository"], &self.root)?;
        Ok(shallow.success() && shallow.stdout_trimmed() == "false")
    }

    /// Fails with [`VcsError::ShallowHistory`] unless the repository holds its whole history, which commit-based
    /// inference needs: a shallow clone makes a window look shorter than it is and the bump smaller.
    pub fn require_full_history(&self) -> Result<(), VcsError> {
        if self.has_full_history()? {
            Ok(())
        } else {
            Err(VcsError::ShallowHistory)
        }
    }

    /// Lists every tag name.
    pub fn list_tags(&self) -> Result<Vec<TagName>, VcsError> {
        let output = GitStdout::of(self.runner.run("git", &["tag", "--list"], &self.root)?)
            .map_err(|output| probe_failed(&["tag", "--list"], &self.root, &output))?;
        Ok(output
            .lines()
            // A legal Git ref is not necessarily safe as a bare CLI positional (a leading `-`).
            .filter_map(|t| TagName::parse(t).ok())
            .collect())
    }

    /// Every tag with the commit it ends at, from one `git for-each-ref`. The commit is `None` when the tag ends at
    /// something else (a tree, a blob, a tag of a tag), which [`Self::resolve_commit`] then decides.
    pub fn tags_with_commits(&self) -> Result<Vec<(TagName, Option<CommitSha>)>, VcsError> {
        let args = [
            "for-each-ref",
            "--format=%(refname:strip=2)%00%(objecttype)%00%(objectname)%00%(*objecttype)%00%(*objectname)",
            "refs/tags",
        ];
        let output = GitStdout::of(self.runner.run("git", &args, &self.root)?)
            .map_err(|output| probe_failed(&args, &self.root, &output))?;
        Ok(output
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\0');
                let name = TagName::parse(fields.next()?).ok()?;
                let (kind, object, peeled_kind, peeled) =
                    (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
                let commit = match (kind, peeled_kind) {
                    ("commit", _) => CommitSha::parse(object).ok(),
                    ("tag", "commit") => CommitSha::parse(peeled).ok(),
                    _ => None,
                };
                Some((name, commit))
            })
            .collect())
    }

    /// The directory every git command runs in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The runner every git command goes through.
    pub(crate) fn runner(&self) -> &dyn CommandRunner {
        self.runner
    }

    /// Rejects an unsupported `git` binary before any Git-dependent operation runs.
    pub fn require_supported_version(&self) -> Result<(), CommandError> {
        let output = self.runner.run("git", &["--version"], &self.root)?;
        crate::check_git_version(&output.stdout)?;
        Ok(())
    }

    /// Whether `self.root` is inside a Git repository.
    pub fn is_repository(&self) -> Result<bool, CommandError> {
        let output =
            self.runner
                .run_with_timeout("git", &["rev-parse", "--git-dir"], &self.root, crate::LOCAL_GIT_TIMEOUT)?;
        Ok(output.exit_code == Some(0))
    }

    /// Resolves a symbolic ref (such as `HEAD` or `refs/remotes/origin/HEAD`), returning `None` when absent.
    pub fn symbolic_ref(&self, refname: &str) -> Option<String> {
        let output = self
            .runner
            .run_quiet("git", &["symbolic-ref", refname], &self.root, crate::LOCAL_GIT_TIMEOUT)
            .ok()?;
        (output.exit_code == Some(0)).then_some(output.stdout)
    }

    /// The full ref `HEAD` points to on `remote` (e.g. `refs/heads/main`), via `git ls-remote --symref`.
    pub fn remote_head_ref(&self, remote: &str, timeout: Duration) -> Option<String> {
        let output = self
            .runner
            .run_quiet("git", &["ls-remote", "--symref", remote, "HEAD"], &self.root, timeout)
            .ok()?;
        if output.exit_code != Some(0) {
            return None;
        }
        // Output line shape: "ref: refs/heads/<branch>\tHEAD".
        output.stdout.lines().find_map(|line| {
            let (target, name) = line.strip_prefix("ref: ")?.split_once('\t')?;
            (name.trim() == "HEAD").then(|| target.to_owned())
        })
    }

    /// Resolves `refs/tags/<tag>` on `endpoint` to its peeled commit (or tag target commit for lightweight tags).
    pub fn resolve_remote_tag(
        &self,
        endpoint: &str,
        tag: &str,
        timeout: Duration,
    ) -> Result<Option<CommitSha>, CommandError> {
        let reference = format!("refs/tags/{tag}");
        let peeled = format!("{reference}^{{}}");
        let output = self.runner.run_quiet(
            "git",
            &["ls-remote", endpoint, &reference, &peeled],
            &self.root,
            timeout,
        )?;
        if output.exit_code != Some(0) {
            return Ok(None);
        }
        let mut tag_object = None;
        let mut commit = None;
        for line in output.stdout.lines() {
            let Some((sha, found)) = line.split_once('\t') else {
                continue;
            };
            match found.trim() {
                found if found == peeled => commit = Some(sha.trim().to_owned()),
                found if found == reference => tag_object = Some(sha.trim().to_owned()),
                _ => {}
            }
        }
        Ok(commit.or(tag_object).and_then(|sha| CommitSha::parse(&sha).ok()))
    }

    /// The first parent commit of `commit`.
    pub fn parent_commit(&self, commit: &CommitSha) -> Result<CommitSha, VcsError> {
        let parent_ref = format!("{}^", commit.as_str());
        let args = ["rev-parse", parent_ref.as_str()];
        let output = self
            .runner
            .run_with_timeout("git", &args, &self.root, crate::LOCAL_GIT_TIMEOUT)?;
        let output = GitStdout::of(output).map_err(|output| probe_failed(&args, &self.root, &output))?;
        CommitSha::parse(output.line()).map_err(|error| VcsError::InvalidCommitSha {
            context: format!("in `git rev-parse {parent_ref}`"),
            message: error.to_string(),
        })
    }

    /// The repository-relative path prefix of `self.root` (empty at the repository toplevel, trailing `/` in a subdir).
    pub fn relative_prefix(&self) -> Result<String, VcsError> {
        let args = ["rev-parse", "--show-prefix"];
        let output = self
            .runner
            .run_with_timeout("git", &args, &self.root, crate::LOCAL_GIT_TIMEOUT)?;
        let output = GitStdout::of(output).map_err(|output| probe_failed(&args, &self.root, &output))?;
        Ok(output.line().to_owned())
    }

    /// Repository-top-relative `(status, path)` changes between `from` and `to` (`A`, `M`, or `D`; no renames).
    pub fn diff_tree_name_status(&self, from: &CommitSha, to: &CommitSha) -> Result<Vec<(String, String)>, VcsError> {
        let args = [
            "diff-tree",
            "--no-commit-id",
            "--name-status",
            "-r",
            "--no-renames",
            "-z",
            from.as_str(),
            to.as_str(),
        ];
        let output = self
            .runner
            .run_with_timeout("git", &args, &self.root, crate::LOCAL_GIT_TIMEOUT)?;
        let output = GitStdout::of(output).map_err(|output| probe_failed(&args, &self.root, &output))?;
        parse_name_status(&output)
    }

    /// Reads many `<rev>:<path>` blobs in one `git cat-file --batch`, returning each in request order.
    pub fn read_blobs_batch(&self, objects: &[String]) -> Result<Vec<BatchBlob>, BatchBlobError> {
        if objects.is_empty() {
            return Ok(Vec::new());
        }
        let mut stdin = String::new();
        for object in objects {
            stdin.push_str(object);
            stdin.push('\n');
        }
        let output = self
            .runner
            .run_with_stdin("git", &["cat-file", "--batch"], &self.root, stdin.as_bytes())?;
        if !output.success() || output.stdout_truncated() {
            return Err(BatchBlobError::NonZeroExit { output });
        }
        parse_batch_blobs(&output.stdout, objects)
    }

    /// Stages `paths` in the index, matching each path literally. Mutates the index, so it requires an [`ApplyPermit`].
    pub fn stage_paths(&self, paths: &[impl AsRef<Path>], _permit: &ApplyPermit) -> Result<(), CommandError> {
        self.run_on_literal_paths(&["add", "--"], paths)
    }

    /// Removes deleted `paths` from the index without touching the working tree. Mutates the index, so it requires an
    /// [`ApplyPermit`].
    pub fn unstage_removed_paths(&self, paths: &[impl AsRef<Path>], _permit: &ApplyPermit) -> Result<(), CommandError> {
        self.run_on_literal_paths(&["rm", "--cached", "--ignore-unmatch", "--"], paths)
    }

    fn run_on_literal_paths(&self, prefix: &[&str], paths: &[impl AsRef<Path>]) -> Result<(), CommandError> {
        let rendered: Vec<Pathspec> = paths.iter().map(|path| Pathspec::literal(path.as_ref())).collect();
        let mut args: Vec<&str> = prefix.to_vec();
        args.extend(rendered.iter().map(Pathspec::as_str));
        let output = self.runner.run("git", &args, &self.root)?;
        if !output.success() {
            return Err(CommandError::Failed {
                program: "git".to_string(),
                output,
            });
        }
        Ok(())
    }

    /// The subset of `paths` that `git check-ignore` reports as ignored, in one `git check-ignore -z --stdin` process.
    pub fn ignored_paths(&self, paths: &[PathBuf]) -> Result<std::collections::BTreeSet<PathBuf>, CommandError> {
        if paths.is_empty() {
            return Ok(std::collections::BTreeSet::new());
        }
        let mut by_arg: std::collections::HashMap<String, &PathBuf> =
            std::collections::HashMap::with_capacity(paths.len());
        let mut stdin = Vec::new();
        for path in paths {
            let arg = check_ignore_arg(path);
            stdin.extend_from_slice(arg.as_bytes());
            stdin.push(0);
            by_arg.entry(arg).or_insert(path);
        }
        let output = self
            .runner
            .run_with_stdin("git", &["check-ignore", "-z", "--stdin"], &self.root, &stdin)?;
        match output.exit_code {
            Some(0) => {
                let stdout = GitStdout::of(output).map_err(|output| CommandError::Failed {
                    program: "git".to_string(),
                    output,
                })?;
                let mut ignored = std::collections::BTreeSet::new();
                for field in stdout.fields() {
                    if let Some(original) = by_arg.get(field) {
                        ignored.insert((*original).clone());
                    } else {
                        let normalized = field.strip_prefix("./").unwrap_or(field);
                        ignored.insert(PathBuf::from(normalized));
                    }
                }
                Ok(ignored)
            }
            Some(1) => Ok(std::collections::BTreeSet::new()),
            _ => Err(CommandError::Failed {
                program: "git".to_string(),
                output,
            }),
        }
    }

    /// The merge-base commit between `rev_a` and `rev_b`, or `None` when either ref cannot be resolved.
    pub fn merge_base(&self, rev_a: &str, rev_b: &str) -> Result<Option<String>, VcsError> {
        reject_flag_rev(rev_a)?;
        reject_flag_rev(rev_b)?;
        let output = self.runner.run("git", &["merge-base", rev_a, rev_b], &self.root)?;
        if output.stdout_truncated() {
            return Err(probe_failed(&["merge-base", rev_a, rev_b], &self.root, &output));
        }
        Ok(GitStdout::of(output).ok().map(|out| out.line().to_owned()))
    }

    /// First-parent commit subjects and the paths they added under `include` (excluding `exclude` when given).
    pub fn first_parent_additions(
        &self,
        include: &Path,
        exclude: Option<&Path>,
    ) -> Result<Vec<FirstParentAddition>, VcsError> {
        let dir = Pathspec::literal(include);
        let excluded = exclude.map(Pathspec::excluded);
        let format = LogEntry::format("%s");
        // Pinned so `log.diffMerges`, `log.showRoot`, and `diff.renames` cannot hide additions.
        let mut args = vec![
            "-c",
            "log.diffMerges=first-parent",
            "log",
            "--no-show-signature",
            "--first-parent",
            "--root",
            "-m",
            "--no-renames",
            "--diff-filter=A",
            "--relative",
            "-z",
            "--name-only",
            format.as_str(),
            "--",
            dir.as_str(),
        ];
        if let Some(excluded) = excluded.as_ref() {
            args.push(excluded.as_str());
        }
        let output = self.runner.run("git", &args, &self.root)?;
        // A repository with no commits has no history to read; every other failure stays an error.
        if !output.success() && output.stderr.contains("does not have any commits yet") {
            return Ok(Vec::new());
        }
        let log = GitStdout::of(output).map_err(|output| {
            VcsError::Git(format!(
                "`git log` failed in `{}`: {}",
                self.root.display(),
                output.redacted_stderr()
            ))
        })?;
        Ok(log
            .log_entries()?
            .into_iter()
            .map(|entry| FirstParentAddition {
                subject: entry.header.to_owned(),
                files: entry.files.into_iter().map(PathBuf::from).collect(),
            })
            .collect())
    }

    /// Resolves `refname` (tag, branch, or partial/full SHA) to the commit
    /// it points at. An unresolvable ref resolves to `Ok(None)`, which
    /// callers treat as "no bound" / "infer over full history".
    pub fn resolve_commit(&self, refname: &str) -> Result<Option<CommitSha>, VcsError> {
        let rev = format!("{refname}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", &rev];
        let output = self.runner.run("git", &args, &self.root)?;

        if output.exit_code == Some(1) {
            return Ok(None);
        }
        if !output.success() {
            return Err(probe_failed(&args, &self.root, &output));
        }
        let sha_str = output.stdout_trimmed();
        if sha_str.is_empty() {
            return Ok(None);
        }
        Ok(CommitSha::parse(sha_str).ok())
    }

    /// Lists non-merge commits reachable from `HEAD`, down to (exclusive) `since_ref` when given, keeping those that
    /// touch at least one of `pathspecs` (empty keeps every commit), each with the files it changed.
    ///
    /// `--full-history`: a commit touching a pathspec counts even when a
    /// later merge discarded its change (e.g. `merge -s ours`); default
    /// history simplification would silently drop it.
    ///
    /// A `since_ref` that is given but does not resolve is
    /// [`VcsError::RefNotFound`], never a silent unbounded walk.
    pub fn commits_since(&self, since_ref: Option<&str>, pathspecs: &[PathBuf]) -> Result<Vec<GitCommit>, VcsError> {
        if let Some(r) = since_ref {
            reject_flag_rev(r)?;
        }
        // `--name-only` lists each commit's files; the flags pin it against `diff.renames`,
        // `log.showRoot` and `diff.relative`, so every file a commit touched is listed relative to the root.
        let mut args: Vec<String> = [
            "log",
            "--no-show-signature",
            // A configured `log.follow` would trace a lone path back past a rename.
            "--no-follow",
            "--no-merges",
            "--full-history",
            "--no-renames",
            "--root",
            "--relative",
            "--name-only",
            "-z",
            &LogEntry::format("%H%n%B"),
        ]
        .map(str::to_owned)
        .into();

        match since_ref {
            Some(r) => args.push(format!("{r}..HEAD")),
            None => args.push("HEAD".to_string()),
        }

        if !pathspecs.is_empty() {
            args.push("--".to_string());
            args.extend(pathspecs.iter().map(|p| Pathspec::literal(p).as_str().to_owned()));
        }

        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = match GitStdout::of(self.runner.run("git", &arg_refs, &self.root)?) {
            Ok(output) => output,
            Err(output) => {
                if let Some(r) = since_ref
                    && self.resolve_commit(r)?.is_none()
                {
                    return Err(VcsError::RefNotFound {
                        ref_name: r.to_string(),
                    });
                }
                if self.head_is_unborn() {
                    return Ok(Vec::new());
                }
                return Err(VcsError::Git(format!(
                    "`git log` failed in `{}`: {}",
                    self.root.display(),
                    output.redacted_stderr()
                )));
            }
        };

        output
            .log_entries()?
            .into_iter()
            .map(|entry| {
                let files = entry.files.into_iter().map(PathBuf::from).collect();
                parse_commit_record(entry.header, files, &self.root)
            })
            .collect()
    }

    /// Lists non-merge commits reachable from `HEAD` for multiple `since_refs` in two Git processes (`rev-list --parents`
    /// plus one bounded `git log`), returning a shared commit list and per-ref index lists aligned with `since_refs`.
    pub fn commits_since_many(
        &self,
        since_refs: &[Option<&CommitSha>],
        pathspecs: &[PathBuf],
    ) -> Result<BatchCommitHistory, VcsError> {
        use std::collections::HashMap;

        if since_refs.is_empty() {
            return Ok(BatchCommitHistory::default());
        }
        let Some(head) = self.resolve_commit("HEAD")? else {
            return Ok(BatchCommitHistory {
                commits: Vec::new(),
                per_ref: vec![Vec::new(); since_refs.len()],
            });
        };
        let mut unique_refs: Vec<&CommitSha> = Vec::new();
        let mut ref_index: HashMap<&str, usize> = HashMap::new();
        for sha in since_refs.iter().flatten().copied() {
            if !ref_index.contains_key(sha.as_str()) {
                let idx = unique_refs.len();
                ref_index.insert(sha.as_str(), idx);
                unique_refs.push(sha);
            }
        }
        let mut rev_stdin = String::from(head.as_str());
        rev_stdin.push('\n');
        for sha in &unique_refs {
            rev_stdin.push_str(sha.as_str());
            rev_stdin.push('\n');
        }
        let rev_out = match GitStdout::of(self.runner.run_with_stdin(
            "git",
            &["rev-list", "--parents", "--topo-order", "--stdin"],
            &self.root,
            rev_stdin.as_bytes(),
        )?) {
            Ok(out) => out,
            Err(output) => {
                for sha in &unique_refs {
                    if self.resolve_commit(sha.as_str())?.is_none() {
                        return Err(VcsError::RefNotFound {
                            ref_name: sha.as_str().to_string(),
                        });
                    }
                }
                return Err(VcsError::Git(format!(
                    "`git rev-list --parents` failed in `{}`: {}",
                    self.root.display(),
                    output.redacted_stderr()
                )));
            }
        };

        // `--topo-order` emits every child strictly before all of its parents, so one forward pass propagates all
        // reachability bitsets without per-ref HashSet allocations.
        let mut nodes: Vec<(&str, Vec<&str>)> = Vec::new();
        let mut sha_to_idx: HashMap<&str, usize> = HashMap::new();
        for line in rev_out.lines() {
            let mut parts = line.split_whitespace();
            if let Some(sha) = parts.next() {
                let idx = nodes.len();
                sha_to_idx.insert(sha, idx);
                nodes.push((sha, parts.collect()));
            }
        }

        let k_count = unique_refs.len();
        let words = (1 + k_count).div_ceil(64);
        let mut masks = vec![0u64; nodes.len() * words];
        let set_bit = |masks: &mut [u64], node: usize, bit: usize| {
            masks[node * words + (bit / 64)] |= 1u64 << (bit % 64);
        };
        let has_bit = |masks: &[u64], node: usize, bit: usize| -> bool {
            (masks[node * words + (bit / 64)] & (1u64 << (bit % 64))) != 0
        };

        if let Some(&head_idx) = sha_to_idx.get(head.as_str()) {
            set_bit(&mut masks, head_idx, 0);
        }
        for (k, sha) in unique_refs.iter().enumerate() {
            let target_idx = match sha_to_idx.get(sha.as_str()).copied() {
                Some(idx) => Some(idx),
                // An annotated tag object SHA peels to its commit in `rev-list` output.
                None => self
                    .resolve_commit(sha.as_str())?
                    .and_then(|peeled| sha_to_idx.get(peeled.as_str()).copied()),
            };
            let Some(idx) = target_idx else {
                return Err(VcsError::RefNotFound {
                    ref_name: sha.as_str().to_string(),
                });
            };
            set_bit(&mut masks, idx, 1 + k);
        }

        for (idx, (_, parent_shas)) in nodes.iter().enumerate() {
            let src = idx * words;
            for &parent_sha in parent_shas {
                if let Some(&parent_idx) = sha_to_idx.get(parent_sha) {
                    let dst = parent_idx * words;
                    for w in 0..words {
                        masks[dst + w] |= masks[src + w];
                    }
                }
            }
        }

        let has_full_history = since_refs.iter().any(Option::is_none);
        let mut all_refs_mask = vec![0u64; words];
        for bit in 0..=k_count {
            all_refs_mask[bit / 64] |= 1u64 << (bit % 64);
        }
        let is_common_excluded = |node: usize| -> bool {
            !has_full_history
                && k_count > 0
                && (0..words).all(|w| (masks[node * words + w] & all_refs_mask[w]) == all_refs_mask[w])
        };

        let mut any_needed = false;
        let mut stops = std::collections::BTreeSet::new();
        for (idx, (_, parent_shas)) in nodes.iter().enumerate() {
            if !has_bit(&masks, idx, 0) || is_common_excluded(idx) {
                continue;
            }
            any_needed = true;
            for &parent_sha in parent_shas {
                if let Some(&parent_idx) = sha_to_idx.get(parent_sha)
                    && is_common_excluded(parent_idx)
                {
                    stops.insert(parent_sha);
                }
            }
        }
        if !any_needed {
            return Ok(BatchCommitHistory {
                commits: Vec::new(),
                per_ref: vec![Vec::new(); since_refs.len()],
            });
        }

        let mut log_stdin = String::from(head.as_str());
        log_stdin.push('\n');
        for stop in stops {
            log_stdin.push('^');
            log_stdin.push_str(stop);
            log_stdin.push('\n');
        }

        let format = LogEntry::format("%H%n%B");
        let rendered_specs: Vec<Pathspec> = pathspecs.iter().map(|p| Pathspec::literal(p)).collect();
        let mut args = vec![
            "log",
            "--no-show-signature",
            "--no-follow",
            "--no-merges",
            "--full-history",
            "--no-renames",
            "--root",
            "--relative",
            "--name-only",
            "-z",
            format.as_str(),
            "--stdin",
        ];
        if !rendered_specs.is_empty() {
            args.push("--");
            args.extend(rendered_specs.iter().map(Pathspec::as_str));
        }

        let log_out = GitStdout::of(
            self.runner
                .run_with_stdin("git", &args, &self.root, log_stdin.as_bytes())?,
        )
        .map_err(|output| {
            VcsError::Git(format!(
                "`git log` failed in `{}`: {}",
                self.root.display(),
                output.redacted_stderr()
            ))
        })?;

        let commits: Vec<GitCommit> = log_out
            .log_entries()?
            .into_iter()
            .map(|entry| {
                let files = entry.files.into_iter().map(PathBuf::from).collect();
                parse_commit_record(entry.header, files, &self.root)
            })
            .collect::<Result<_, _>>()?;

        let mut per_ref = Vec::with_capacity(since_refs.len());
        for since_ref in since_refs {
            match since_ref {
                None => per_ref.push((0..commits.len()).collect()),
                Some(sha) => {
                    let bit = 1 + ref_index[sha.as_str()];
                    per_ref.push(
                        commits
                            .iter()
                            .enumerate()
                            .filter_map(|(pos, commit)| {
                                sha_to_idx
                                    .get(commit.sha.as_str())
                                    .is_none_or(|&idx| !has_bit(&masks, idx, bit))
                                    .then_some(pos)
                            })
                            .collect(),
                    );
                }
            }
        }
        Ok(BatchCommitHistory { commits, per_ref })
    }

    /// Tracked paths relative to the root that differ between each commit in `bases` and `target`, in one
    /// `git diff-tree --stdin` process. Bases with no differences are absent from the returned map.
    pub fn paths_differing_between_batch(
        &self,
        bases: &[&str],
        target: &str,
    ) -> Result<std::collections::BTreeMap<String, Vec<PathBuf>>, VcsError> {
        if bases.is_empty() {
            return Ok(std::collections::BTreeMap::new());
        }
        let mut stdin = String::new();
        for base in bases {
            stdin.push_str(base);
            stdin.push(' ');
            stdin.push_str(target);
            stdin.push('\n');
        }
        let format = LogEntry::format("%H");
        let args = [
            "diff-tree",
            "-r",
            "--no-renames",
            "--relative",
            "--name-only",
            "-z",
            format.as_str(),
            "--stdin",
        ];
        let output = GitStdout::of(self.runner.run_with_stdin("git", &args, &self.root, stdin.as_bytes())?).map_err(
            |output| {
                VcsError::Git(format!(
                    "`git diff-tree --stdin` failed in `{}`: {}",
                    self.root.display(),
                    output.redacted_stderr()
                ))
            },
        )?;
        let mut by_base = std::collections::BTreeMap::new();
        for entry in output.log_entries()? {
            by_base.insert(
                entry.header.to_owned(),
                entry.files.into_iter().map(PathBuf::from).collect(),
            );
        }
        Ok(by_base)
    }

    /// A repository with no commits yet; a damaged one must not look empty, so HEAD is not peeled.
    fn head_is_unborn(&self) -> bool {
        self.runner
            .run("git", &["rev-parse", "--verify", "--quiet", "HEAD"], &self.root)
            .is_ok_and(|output| output.exit_code == Some(1))
    }

    /// Tracked paths, relative to the root and limited to it and to `pathspecs` (empty is everything), whose worktree
    /// contents differ from `since_ref`.
    pub fn paths_differing_from(&self, since_ref: &str, pathspecs: &[PathBuf]) -> Result<Vec<PathBuf>, VcsError> {
        self.diff_paths(false, since_ref, pathspecs)
    }

    /// Staged (index) paths, relative to the root and limited to it and to `pathspecs` (empty is everything), differing
    /// from `since_ref`.
    pub fn staged_paths_differing_from(
        &self,
        since_ref: &str,
        pathspecs: &[PathBuf],
    ) -> Result<Vec<PathBuf>, VcsError> {
        self.diff_paths(true, since_ref, pathspecs)
    }

    fn diff_paths(&self, cached: bool, since_ref: &str, pathspecs: &[PathBuf]) -> Result<Vec<PathBuf>, VcsError> {
        reject_flag_rev(since_ref)?;
        let pathspecs: Vec<Pathspec> = pathspecs.iter().map(|path| Pathspec::literal(path)).collect();
        let mut args = vec!["diff"];
        if cached {
            args.push("--cached");
        }
        args.extend(["--no-renames", "--relative", "--name-only", "-z", since_ref, "--"]);
        args.extend(pathspecs.iter().map(Pathspec::as_str));
        self.name_only(&args)
    }

    /// Tracked paths, relative to the root and limited to it.
    pub fn tracked_paths(&self) -> Result<Vec<PathBuf>, VcsError> {
        self.name_only(&["ls-files", "-z"])
    }

    /// Untracked paths that are not ignored, relative to the root and limited to it.
    pub fn untracked_paths(&self) -> Result<Vec<PathBuf>, VcsError> {
        self.name_only(&["ls-files", "--others", "--exclude-standard", "-z"])
    }

    /// The object id each `<revision>:<path>` names, `None` for one that names nothing, from one `git cat-file
    /// --batch-check`. An empty path names the revision's root tree. Two specs name the same content exactly when their
    /// ids are equal, so this compares directories at two commits without reading either.
    pub fn object_ids(&self, specs: &[String]) -> Result<Vec<Option<String>>, VcsError> {
        if specs.is_empty() {
            return Ok(Vec::new());
        }
        let args = ["cat-file", "--batch-check"];
        let stdin = specs.join("\n") + "\n";
        let output = GitStdout::of(self.runner.run_with_stdin("git", &args, &self.root, stdin.as_bytes())?)
            .map_err(|output| probe_failed(&args, &self.root, &output))?;
        let malformed = |detail: String| VcsError::MalformedLogOutput {
            detail: format!("in `{}`: {detail}", self.root.display()),
        };
        let lines: Vec<&str> = output.lines().collect();
        if lines.len() != specs.len() {
            return Err(malformed(format!(
                "`git cat-file --batch-check` answered {} lines for {} objects",
                lines.len(),
                specs.len()
            )));
        }
        specs
            .iter()
            .zip(lines)
            .map(|(spec, line)| {
                if line.strip_prefix(spec.as_str()) == Some(" missing") {
                    return Ok(None);
                }
                match line.split(' ').next() {
                    Some(id) if CommitSha::parse(id).is_ok() => Ok(Some(id.to_owned())),
                    _ => Err(malformed(format!("`{spec}` was answered with `{line}`"))),
                }
            })
            .collect()
    }

    fn name_only(&self, args: &[&str]) -> Result<Vec<PathBuf>, VcsError> {
        let output = GitStdout::of(self.runner.run("git", args, &self.root)?).map_err(|output| {
            VcsError::Git(format!(
                "`git {}` failed in `{}`: {}",
                args[0],
                self.root.display(),
                output.redacted_stderr()
            ))
        })?;
        Ok(output.fields().map(PathBuf::from).collect())
    }

    /// Creates the tag `name` at `target_sha`: annotated with `message`
    /// when `Some`, lightweight when `None`. Fails if the tag already
    /// exists. Writes a ref, so it requires an [`ApplyPermit`].
    pub fn create_tag(
        &self,
        name: &str,
        target_sha: &CommitSha,
        message: Option<&str>,
        sign: TagSignPolicy,
        _permit: &ApplyPermit,
    ) -> Result<(), VcsError> {
        let identity = match message {
            Some(_) => self.tagger_identity_override(target_sha)?,
            None => None,
        };
        let mut args: Vec<&str> = Vec::new();
        if let Some([name_config, email_config]) = &identity {
            args.extend(["-c", name_config.as_str(), "-c", email_config.as_str()]);
        }
        // `--` ends option parsing so `name` can never be misread as a flag.
        args.push("tag");
        if let Some(msg) = message {
            args.extend(["-a", "-m", msg]);
        }
        if matches!(sign, TagSignPolicy::ForceUnsigned) {
            args.push("--no-sign");
        }
        args.extend(["--", name, target_sha.as_str()]);
        let output = self.runner.run("git", &args, &self.root)?;
        if !output.success() {
            return Err(VcsError::Git(format!(
                "`git tag` failed in `{}`: {}",
                self.root.display(),
                output.redacted_stderr()
            )));
        }
        Ok(())
    }

    /// `None` when Git can resolve a committer identity itself. Otherwise the
    /// target commit's committer, as `-c` overrides, since an annotated tag
    /// needs a tagger and a release runner's checkout often configures none.
    fn tagger_identity_override(&self, target_sha: &CommitSha) -> Result<Option<[String; 2]>, VcsError> {
        let ident = self.runner.run("git", &["var", "GIT_COMMITTER_IDENT"], &self.root)?;
        if ident.success() {
            return Ok(None);
        }
        let commit = self
            .runner
            .run("git", &["cat-file", "commit", target_sha.as_str()], &self.root)?;
        let committer = commit
            .stdout
            .lines()
            .take_while(|line| !line.is_empty())
            .find_map(|line| line.strip_prefix("committer "))
            .and_then(|ident| ident.split_once(" <"))
            .and_then(|(name, rest)| Some((name, rest.split_once('>')?.0)));
        match committer {
            Some((name, email)) if commit.success() && !name.is_empty() && !email.is_empty() => {
                Ok(Some([format!("user.name={name}"), format!("user.email={email}")]))
            }
            _ => Err(VcsError::Git(format!(
                "no Git identity for the tagger and could not read the committer of `{}`: {}",
                target_sha.as_str(),
                commit.redacted_stderr()
            ))),
        }
    }
}

/// Whether `path` can be passed verbatim as a line to `git hash-object --stdin-paths` (which splits on newlines and
/// unquotes lines starting with `"`).
pub(crate) fn is_stdin_path_safe(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\n', '\r']) && !path.starts_with('"')
}

/// Reads `--name-status -z` output: NUL-terminated status (`A`, `M`, or `D`) and unquoted path fields.
fn parse_name_status(output: &GitStdout) -> Result<Vec<(String, String)>, VcsError> {
    let mut fields = output.fields();
    let mut changed = Vec::new();
    while let Some(status) = fields.next().filter(|status| !status.is_empty()) {
        let path = fields.next().unwrap_or_default();
        if !matches!(status, "A" | "M" | "D") || path.is_empty() {
            return Err(VcsError::MalformedDiffOutput {
                detail: format!("name-status reported an unexpected status/path: `{status}` `{path}`"),
            });
        }
        changed.push((status.to_string(), path.to_string()));
    }
    Ok(changed)
}

/// Reads one `%H%n%B` commit header, splitting the raw message on its first blank line into `summary`/`body`.
fn parse_commit_record(record: &str, files: Vec<PathBuf>, cwd: &Path) -> Result<GitCommit, VcsError> {
    // Split before trimming: an empty message leaves `<sha>\n`, which is a commit, not a malformed record.
    let Some((sha_str, message)) = record.split_once('\n') else {
        return Err(VcsError::MalformedLogOutput {
            detail: format!(
                "in `{}`: expected a `<sha>\\n<message>` record, got: {record:?}",
                cwd.display()
            ),
        });
    };

    let sha = CommitSha::parse(sha_str).map_err(|e| VcsError::InvalidCommitSha {
        context: format!("in `git log` output in `{}`", cwd.display()),
        message: e.to_string(),
    })?;

    let message = message.trim_end_matches('\n').replace("\r\n", "\n");
    let (summary, body) = match message.split_once("\n\n") {
        Some((title, rest)) => (title.trim_end().to_string(), Some(rest.to_string())),
        None => (message.trim_end().to_string(), None),
    };

    Ok(GitCommit {
        sha,
        summary,
        body,
        files,
    })
}

#[cfg(test)]
mod tests;
