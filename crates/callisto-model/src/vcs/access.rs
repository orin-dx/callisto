//! Git access by shelling the real `git` binary through a
//! [`crate::CommandRunner`].

use std::path::{Path, PathBuf};

use crate::release_pr::REGULAR_FILE_MODE;
use crate::{ApplyPermit, CommandOutput, CommandRunner, CommitSha, StagedChangeKindV1, StagedChangeV1, TagName};

use crate::vcs::{GitCommit, GitStdout, LogEntry, Pathspec, TagSignPolicy, VcsError};

/// Every Git read and write callisto performs, each one `git` subprocess
/// run in `root` through a [`CommandRunner`].
pub struct GitAccess<'r> {
    runner: &'r dyn CommandRunner,
    root: PathBuf,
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
                    self.verify_staged_blob(&root, &entry.path, &entry.new_sha)?;
                    Some(bytes)
                }
                _ => None,
            };
            changes.push(StagedChangeV1 {
                path: entry.path,
                kind,
                new_mode: entry.new_mode,
                contents,
            });
        }
        Ok(changes)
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

    /// The text of `path` (relative to this root) in `rev`'s tree, decoded lossily; `None` when it is absent.
    pub fn read_at(&self, rev: &str, path: &Path) -> Result<Option<String>, VcsError> {
        if !self.path_exists_at(rev, path)? {
            return Ok(None);
        }
        let spec = format!("{rev}:./{}", path.display());
        let args = ["show", &spec];
        let output = GitStdout::of(self.runner.run("git", &args, &self.root)?)
            .map_err(|output| probe_failed(&args, &self.root, &output))?;
        Ok(Some(output.into_text()))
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

    /// Lists tag names, optionally filtered by `glob` (a [`globset::Glob`]
    /// pattern; `None` matches every tag).
    ///
    /// Always fetches the full tag list and filters locally with the same
    /// `globset` matcher `callisto-graph`'s `tags::matching_tags` uses, never
    /// `git tag --list <pattern>`'s different glob dialect.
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

    pub fn list_tags(&self, glob: Option<&str>) -> Result<Vec<TagName>, VcsError> {
        let output = GitStdout::of(self.runner.run("git", &["tag", "--list"], &self.root)?)
            .map_err(|output| probe_failed(&["tag", "--list"], &self.root, &output))?;
        let all = output.lines();

        let matcher = glob.map(crate::vcs::compile_tag_glob).transpose()?;

        Ok(all
            .filter(|t| matcher.as_ref().is_none_or(|m| m.is_match(t)))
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
    pub fn runner(&self) -> &dyn CommandRunner {
        self.runner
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

    /// Lists non-merge commits reachable from `HEAD`, down to (exclusive) `since_ref` when given, once per path set:
    /// entry `i` keeps the commits touching at least one of `path_sets[i]`, and an empty set keeps every commit. One
    /// `git log` answers every set.
    ///
    /// `--full-history`: a commit touching a pathspec counts even when a
    /// later merge discarded its change (e.g. `merge -s ours`); default
    /// history simplification would silently drop it.
    ///
    /// A `since_ref` that is given but does not resolve is
    /// [`VcsError::RefNotFound`], never a silent unbounded walk.
    pub fn commits_since(
        &self,
        since_ref: Option<&str>,
        path_sets: &[&[PathBuf]],
    ) -> Result<Vec<Vec<GitCommit>>, VcsError> {
        if path_sets.is_empty() {
            return Ok(Vec::new());
        }
        // `--name-only` lists each commit's files for attribution; the flags pin it against `diff.renames`,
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

        if path_sets.iter().all(|set| !set.is_empty()) {
            let union: std::collections::BTreeSet<&PathBuf> = path_sets.iter().copied().flatten().collect();
            args.push("--".to_string());
            args.extend(union.into_iter().map(|p| Pathspec::literal(p).as_str().to_owned()));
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
                    return Ok(vec![Vec::new(); path_sets.len()]);
                }
                return Err(VcsError::Git(format!(
                    "`git log` failed in `{}`: {}",
                    self.root.display(),
                    output.redacted_stderr()
                )));
            }
        };

        // A literal pathspec selects the path itself and everything below it; `.` selects the whole root.
        let dirs: Vec<Vec<PathBuf>> = path_sets
            .iter()
            .map(|set| {
                set.iter()
                    .map(|p| p.components().filter(|c| *c != std::path::Component::CurDir).collect())
                    .collect()
            })
            .collect();
        let mut by_set = vec![Vec::new(); path_sets.len()];
        for entry in output.log_entries()? {
            let commit = parse_commit_record(entry.header, &self.root)?;
            for (dirs, commits) in dirs.iter().zip(&mut by_set) {
                let touches = |file: &&str| dirs.iter().any(|dir| Path::new(file).starts_with(dir));
                if dirs.is_empty() || entry.files.iter().any(touches) {
                    commits.push(commit.clone());
                }
            }
        }
        Ok(by_set)
    }

    /// A repository with no commits yet; a damaged one must not look empty, so HEAD is not peeled.
    fn head_is_unborn(&self) -> bool {
        self.runner
            .run("git", &["rev-parse", "--verify", "--quiet", "HEAD"], &self.root)
            .is_ok_and(|output| output.exit_code == Some(1))
    }

    /// Tracked paths, relative to the root and limited to it, whose worktree
    /// contents differ from `since_ref`.
    pub fn paths_differing_from(&self, since_ref: &str) -> Result<Vec<PathBuf>, VcsError> {
        self.name_only(&[
            "diff",
            "--no-renames",
            "--relative",
            "--name-only",
            "-z",
            since_ref,
            "--",
        ])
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

/// Reads one `%H%n%B` commit header, splitting the raw message on its first blank line into `summary`/`body`.
fn parse_commit_record(record: &str, cwd: &Path) -> Result<GitCommit, VcsError> {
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

    Ok(GitCommit { sha, summary, body })
}

#[cfg(test)]
mod tests;
