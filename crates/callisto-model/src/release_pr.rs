//! Typed, provider-neutral decisions for a managed release pull request.
//!
//! This is deliberately pre-merge collaboration policy, rather than durable
//! release authority. The values name a narrow, credential-free observation
//! and the one forge mutation sequence that an executor may perform.
//!
//! The executor never pushes Git objects directly: on a public repository,
//! GitHub's automatic `GITHUB_TOKEN` cannot write to `.github/workflows/*`
//! through the Git push protocol or through the forge commit API's own
//! `fileChanges`, on any ref. The managed branch is instead updated by
//! committing only non-workflow changes onto a deterministic staging branch
//! rooted at the current base commit (so it inherits the base's current
//! workflow content without writing to that path at all), then moving the
//! managed branch's ref onto that commit -- a ref update is not itself a
//! write to `.github/workflows/*` and is not subject to the restriction.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::{CommitSha, GitHubRepository};

/// Explicit identity and presentation configuration for one managed release PR.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "ReleasePrConfigWireV1", rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrConfigV1 {
    schema_version: u8,
    pub repository: GitHubRepository,
    base_branch: String,
    release_branch: String,
}

impl ReleasePrConfigV1 {
    pub const SCHEMA_VERSION: u8 = 1;

    pub fn new(
        repository: GitHubRepository,
        base_branch: String,
        release_branch: String,
    ) -> Result<Self, ReleasePrDecisionError> {
        validate_branch("base branch", &base_branch)?;
        validate_branch("managed release branch", &release_branch)?;
        Ok(Self {
            schema_version: Self::SCHEMA_VERSION,
            repository,
            base_branch,
            release_branch,
        })
    }

    /// The release branch of a base branch: one per base, so a run for one cannot overwrite another's.
    pub fn release_branch_for(base_branch: &str, default_branch: &str) -> Result<String, ReleasePrDecisionError> {
        validate_branch("default branch", default_branch)?;
        Ok(if base_branch == default_branch {
            "callisto/version-packages".to_string()
        } else {
            // Not under `version-packages/` (Git cannot hold both) or `--` (the default branch's managed shape).
            format!("callisto/version-packages-for/{base_branch}")
        })
    }

    /// The deterministic staging branch this config's release branch commits
    /// through before any managed-branch ref is moved.
    pub fn staging_branch(&self) -> String {
        format!("{}--staging", self.release_branch)
    }
}

/// The on-the-wire shape of [`ReleasePrConfigV1`], before its invariants are checked.
///
/// Deserializing this (rather than `ReleasePrConfigV1` itself) then calling
/// [`ReleasePrConfigV1::from_wire`] keeps a caller's own typed
/// [`ReleasePrDecisionError`] (e.g. `E142`) intact -- deserializing straight into
/// `ReleasePrConfigV1` still validates, but folds a validation failure into a generic
/// `serde` string error, losing the code.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrConfigWireV1 {
    pub schema_version: u8,
    pub repository: GitHubRepository,
    pub base_branch: String,
    pub release_branch: String,
}

impl ReleasePrConfigV1 {
    /// Validates an already-parsed wire value into a well-formed config.
    pub fn from_wire(wire: ReleasePrConfigWireV1) -> Result<Self, ReleasePrDecisionError> {
        check_schema_version(wire.schema_version, Self::SCHEMA_VERSION, "release PR configuration")?;
        Self::new(wire.repository, wire.base_branch, wire.release_branch)
    }
}

impl TryFrom<ReleasePrConfigWireV1> for ReleasePrConfigV1 {
    type Error = ReleasePrDecisionError;

    fn try_from(wire: ReleasePrConfigWireV1) -> Result<Self, Self::Error> {
        Self::from_wire(wire)
    }
}

/// A credential-free observation supplied by a forge adapter before planning.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "ReleasePrSnapshotWireV2", rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrSnapshotV2 {
    schema_version: u8,
    pub repository: GitHubRepository,
    base_branch: String,
    pub base_commit: CommitSha,
    open_pull_requests: Vec<ReleasePrPullRequestV2>,
}

impl ReleasePrSnapshotV2 {
    pub const SCHEMA_VERSION: u8 = 2;

    pub fn new(
        repository: GitHubRepository,
        base_branch: String,
        base_commit: CommitSha,
        mut open_pull_requests: Vec<ReleasePrPullRequestV2>,
    ) -> Result<Self, ReleasePrDecisionError> {
        validate_branch("base branch", &base_branch)?;
        let mut numbers = open_pull_requests.iter().map(|pr| pr.number).collect::<Vec<_>>();
        numbers.sort_unstable();
        if numbers.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(ReleasePrDecisionError::DuplicatePullRequestNumber);
        }
        open_pull_requests.sort_by_key(|pr| pr.number);
        Ok(Self {
            schema_version: Self::SCHEMA_VERSION,
            repository,
            base_branch,
            base_commit,
            open_pull_requests,
        })
    }
}

/// The on-the-wire shape of [`ReleasePrSnapshotV2`], before its invariants are checked.
/// See [`ReleasePrConfigWireV1`] for why the CLI deserializes this instead of
/// `ReleasePrSnapshotV2` directly.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrSnapshotWireV2 {
    pub schema_version: u8,
    pub repository: GitHubRepository,
    pub base_branch: String,
    pub base_commit: CommitSha,
    pub open_pull_requests: Vec<ReleasePrPullRequestV2>,
}

impl ReleasePrSnapshotV2 {
    /// Validates an already-parsed wire value into a well-formed snapshot.
    pub fn from_wire(wire: ReleasePrSnapshotWireV2) -> Result<Self, ReleasePrDecisionError> {
        check_schema_version(wire.schema_version, Self::SCHEMA_VERSION, "release PR snapshot")?;
        Self::new(
            wire.repository,
            wire.base_branch,
            wire.base_commit,
            wire.open_pull_requests,
        )
    }
}

impl TryFrom<ReleasePrSnapshotWireV2> for ReleasePrSnapshotV2 {
    type Error = ReleasePrDecisionError;

    fn try_from(wire: ReleasePrSnapshotWireV2) -> Result<Self, Self::Error> {
        Self::from_wire(wire)
    }
}

/// One open pull request observed by a forge adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrPullRequestV2 {
    pub number: u64,
    pub head_repository: GitHubRepository,
    pub head_branch: String,
    /// The pull request's current head commit. Re-observed and compared on
    /// every `verify_snapshot` call so a moved head is caught before the
    /// executor's non-compare-and-swap ref update.
    pub head_commit: CommitSha,
}

/// A closed release-PR operation selected by Callisto.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "kind",
    deny_unknown_fields
)]
pub enum ReleasePrActionV2 {
    Noop {
        reason: ReleasePrNoopReasonV1,
    },
    Create {
        branch: String,
        staging_branch: String,
    },
    Update {
        pull_request_number: u64,
        branch: String,
        expected_head_commit: CommitSha,
        staging_branch: String,
    },
}

/// The packages a release PR would version, each with its target version; never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRelease {
    packages: std::collections::BTreeMap<crate::PackageId, crate::Version>,
}

impl PendingRelease {
    /// `None` when nothing would be versioned.
    pub fn new(packages: impl IntoIterator<Item = (crate::PackageId, crate::Version)>) -> Option<Self> {
        let packages: std::collections::BTreeMap<_, _> = packages.into_iter().collect();
        (!packages.is_empty()).then_some(Self { packages })
    }

    pub fn packages(&self) -> impl Iterator<Item = (&crate::PackageId, &crate::Version)> {
        self.packages.iter()
    }
}

/// Why a release-PR run is intentionally mutation-free.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum ReleasePrNoopReasonV1 {
    NoPendingChangesets,
}

/// Versioned output of managed release-PR policy derivation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "ReleasePrDecisionWireV2", rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrDecisionV2 {
    schema_version: u8,
    pub config: ReleasePrConfigV1,
    pub snapshot: ReleasePrSnapshotV2,
    pub action: ReleasePrActionV2,
}

impl ReleasePrDecisionV2 {
    pub const SCHEMA_VERSION: u8 = 2;

    /// Derives the only permitted action from fresh workspace and forge facts; with nothing pending it is a no-op.
    pub fn derive(
        pending: Option<&PendingRelease>,
        config: &ReleasePrConfigV1,
        snapshot: &ReleasePrSnapshotV2,
    ) -> Result<Self, ReleasePrDecisionError> {
        let release = Self::release_action(config, snapshot)?;
        let action = match pending {
            Some(_) => release,
            None => ReleasePrActionV2::Noop {
                reason: ReleasePrNoopReasonV1::NoPendingChangesets,
            },
        };
        Ok(Self {
            schema_version: Self::SCHEMA_VERSION,
            config: config.clone(),
            snapshot: snapshot.clone(),
            action,
        })
    }

    /// The create or update a pending release takes against this snapshot.
    fn release_action(
        config: &ReleasePrConfigV1,
        snapshot: &ReleasePrSnapshotV2,
    ) -> Result<ReleasePrActionV2, ReleasePrDecisionError> {
        if snapshot.repository != config.repository || snapshot.base_branch != config.base_branch {
            return Err(ReleasePrDecisionError::SnapshotIdentityMismatch);
        }

        let staging_branch = config.staging_branch();
        let mut eligible = Vec::new();
        for pr in &snapshot.open_pull_requests {
            if pr.head_branch == staging_branch {
                return Err(ReleasePrDecisionError::StagingBranchPullRequest { number: pr.number });
            }
            let shape = managed_branch_shape(&config.release_branch, &pr.head_branch)?;
            if shape.is_some() {
                if pr.head_repository != config.repository {
                    return Err(ReleasePrDecisionError::ForeignManagedPullRequest {
                        number: pr.number,
                        repository: pr.head_repository.clone(),
                    });
                }
                eligible.push(pr);
            }
        }
        if eligible.len() > 1 {
            return Err(ReleasePrDecisionError::AmbiguousManagedPullRequests { count: eligible.len() });
        }

        Ok(match eligible.first() {
            Some(pr) => ReleasePrActionV2::Update {
                pull_request_number: pr.number,
                branch: pr.head_branch.clone(),
                expected_head_commit: pr.head_commit.clone(),
                staging_branch,
            },
            None => ReleasePrActionV2::Create {
                branch: config.release_branch.clone(),
                staging_branch,
            },
        })
    }

    /// Rejects any post-decision forge state change before the executor mutates.
    pub fn verify_snapshot(&self, observed: &ReleasePrSnapshotV2) -> Result<(), ReleasePrDecisionError> {
        if observed != &self.snapshot {
            return Err(ReleasePrDecisionError::SnapshotChanged);
        }
        Ok(())
    }

    /// Allows only the selected PR head change performed by this executor.
    pub fn verify_snapshot_after_update(
        &self,
        observed: &ReleasePrSnapshotV2,
        applied_head: &CommitSha,
    ) -> Result<(), ReleasePrDecisionError> {
        let ReleasePrActionV2::Update {
            pull_request_number, ..
        } = &self.action
        else {
            return Err(ReleasePrDecisionError::SnapshotChanged);
        };
        if Self::release_action(&self.config, &self.snapshot)? != self.action {
            return Err(ReleasePrDecisionError::SnapshotChanged);
        }
        let mut expected = self.clone();
        let pr = expected
            .snapshot
            .open_pull_requests
            .iter_mut()
            .find(|pr| pr.number == *pull_request_number)
            .ok_or(ReleasePrDecisionError::SnapshotChanged)?;
        if &pr.head_commit == applied_head {
            return Err(ReleasePrDecisionError::SnapshotChanged);
        }
        pr.head_commit = applied_head.clone();
        expected.verify_snapshot(observed)
    }
}

/// The on-the-wire shape of [`ReleasePrDecisionV2`], with its nested config and
/// snapshot still unvalidated. See [`ReleasePrConfigWireV1`] for why the CLI
/// deserializes this instead of `ReleasePrDecisionV2` directly.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrDecisionWireV2 {
    pub schema_version: u8,
    pub config: ReleasePrConfigWireV1,
    pub snapshot: ReleasePrSnapshotWireV2,
    pub action: ReleasePrActionV2,
}

impl ReleasePrDecisionV2 {
    /// Validates an already-parsed wire value, including its nested config and snapshot,
    /// into a well-formed decision.
    pub fn from_wire(wire: ReleasePrDecisionWireV2) -> Result<Self, ReleasePrDecisionError> {
        check_schema_version(wire.schema_version, Self::SCHEMA_VERSION, "release PR decision")?;
        Ok(Self {
            schema_version: wire.schema_version,
            config: ReleasePrConfigV1::from_wire(wire.config)?,
            snapshot: ReleasePrSnapshotV2::from_wire(wire.snapshot)?,
            action: wire.action,
        })
    }
}

impl TryFrom<ReleasePrDecisionWireV2> for ReleasePrDecisionV2 {
    type Error = ReleasePrDecisionError;

    fn try_from(wire: ReleasePrDecisionWireV2) -> Result<Self, Self::Error> {
        Self::from_wire(wire)
    }
}

/// Invalid or unsafe release-PR observations and policies.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, miette::Diagnostic)]
pub enum ReleasePrDecisionError {
    #[error("release PR repository `{repository}` is invalid")]
    #[diagnostic(
        code(E141),
        help("Use the exact GitHub owner/repository identity, for example `orin-dx/callisto`.")
    )]
    InvalidRepository { repository: String },
    #[error("release PR {kind} `{branch}` is not a safe Git branch name")]
    #[diagnostic(code(E142), help("Use a non-empty Git ref name without whitespace, control characters, `..`, `@{{`, or shell-sensitive prefixes."))]
    InvalidBranch { kind: &'static str, branch: String },
    #[error("release PR snapshot contains the same pull request number more than once")]
    #[diagnostic(
        code(E143),
        help("Refresh the forge snapshot and pass each open pull request exactly once.")
    )]
    DuplicatePullRequestNumber,
    #[error("release PR snapshot does not match the configured repository or base branch")]
    #[diagnostic(
        code(E144),
        help(
            "Collect the snapshot for the configured repository and base branch immediately before calling Callisto."
        )
    )]
    SnapshotIdentityMismatch,
    #[error("managed release PR #{number} comes from foreign repository `{repository}`")]
    #[diagnostic(
        code(E145),
        help("Do not treat a fork branch as Callisto-managed; close or rename the lookalike before retrying.")
    )]
    ForeignManagedPullRequest { number: u64, repository: GitHubRepository },
    #[error("found {count} open managed release PRs")]
    #[diagnostic(
        code(E146),
        help("Resolve the ambiguous managed PRs manually before running the release action again.")
    )]
    AmbiguousManagedPullRequests { count: usize },
    #[error("managed release branch `{branch}` has an invalid SHA suffix")]
    #[diagnostic(
        code(E147),
        help(
            "Use the canonical branch or the canonical branch followed by `--` and one lowercase forty-hex commit SHA."
        )
    )]
    MalformedManagedBranch { branch: String },
    #[error("release PR snapshot changed after Callisto made its decision")]
    #[diagnostic(
        code(E148),
        help("Re-run `callisto release-pr decide` with a fresh snapshot; no forge mutation was made.")
    )]
    SnapshotChanged,
    #[error("commit plan for base commit `{base_commit}` has no file changes")]
    #[diagnostic(
        code(E149),
        help("An empty commit plan means nothing was staged; check the version command actually ran.")
    )]
    EmptyCommitPlan { base_commit: String },
    #[error("path `{path}` has unsupported Git mode `{mode:o}`")]
    #[diagnostic(
        code(E150),
        help("The forge commit API can only create plain, non-executable regular files; commit an executable bit, symlink, or submodule change through a privileged token instead.")
    )]
    UnsupportedFileMode { path: String, mode: u32 },
    #[error("path `{path}` has unsupported change kind `{kind:?}`")]
    #[diagnostic(
        code(E151),
        help("Renames, copies, type changes, and unmerged paths cannot be expressed as forge commit additions/deletions; stage a plain add/modify/delete instead.")
    )]
    UnsupportedChangeKind { path: String, kind: StagedChangeKindV1 },
    #[error("commit plan is {bytes} bytes, exceeding the {limit} byte limit")]
    #[diagnostic(
        code(E152),
        help("Split the release into smaller changesets, or reduce large generated files (for example a monolithic CHANGELOG) before retrying.")
    )]
    CommitPlanTooLarge { bytes: usize, limit: usize },
    #[error("path `{path}` may not appear in a forge commit plan")]
    #[diagnostic(
        code(E153),
        help("The executor never writes `.github/workflows/*`, `.git/*`, or unsafe paths through the forge commit API; those are inherited unchanged from the base commit.")
    )]
    ForbiddenCommitPlanPath { path: String },
    #[error("pull request #{number} targets the internal staging branch")]
    #[diagnostic(
        code(E154),
        help("The `<release-branch>--staging` branch is reserved for the executor's own commit staging; close or rename a pull request opened against it before retrying.")
    )]
    StagingBranchPullRequest { number: u64 },
    #[error("unsupported {type_name} schema version {found}; this build reads version {expected}")]
    #[diagnostic(
        code(E155),
        help("write this file again with this build: the release-PR action writes the snapshot and config, and `callisto release-pr decide` the decision; a build reads only the release files it writes")
    )]
    UnsupportedSchemaVersion {
        type_name: &'static str,
        found: u8,
        expected: u8,
    },
}

/// Checked directly by [`ReleasePrConfigV1::from_wire`] and friends, so a schema mismatch
/// keeps its own typed error instead of folding into a generic `serde` string.
fn check_schema_version(found: u8, expected: u8, type_name: &'static str) -> Result<(), ReleasePrDecisionError> {
    if found == expected {
        Ok(())
    } else {
        Err(ReleasePrDecisionError::UnsupportedSchemaVersion {
            type_name,
            found,
            expected,
        })
    }
}

fn validate_branch(kind: &'static str, branch: &str) -> Result<(), ReleasePrDecisionError> {
    let valid = !branch.is_empty()
        && !branch.starts_with('-')
        && !branch.starts_with('/')
        && !branch.ends_with('/')
        && !branch.contains("//")
        && !branch.contains("..")
        && !branch.contains("@{")
        && branch != "@"
        && branch
            .split('/')
            .all(|part| !part.starts_with('.') && !part.ends_with(".lock"))
        && branch.chars().all(|ch| {
            !ch.is_ascii_control() && !ch.is_whitespace() && !matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        });
    if valid {
        Ok(())
    } else {
        Err(ReleasePrDecisionError::InvalidBranch {
            kind,
            branch: branch.to_string(),
        })
    }
}

fn managed_branch_shape(canonical: &str, branch: &str) -> Result<Option<()>, ReleasePrDecisionError> {
    if branch == canonical {
        return Ok(Some(()));
    }
    let Some(suffix) = branch.strip_prefix(&format!("{canonical}--")) else {
        return Ok(None);
    };
    if suffix.len() == 40
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        Ok(Some(()))
    } else {
        Err(ReleasePrDecisionError::MalformedManagedBranch {
            branch: branch.to_string(),
        })
    }
}

/// The regular-file Git mode `createCommitOnBranch` can express. Any other
/// mode (executable, symlink, submodule) is refused by [`ReleasePrCommitPlanV1::from_changes`].
pub const REGULAR_FILE_MODE: u32 = 0o100644;

/// A conservative, unmeasured ceiling on total commit-plan content bytes. A
/// live measurement against GitHub's `createCommitOnBranch` size limit was
/// inconclusive (a client-side tooling failure in the measuring script, not
/// a server response); this stays comfortably below every documented and
/// observed limit while leaving ample headroom over today's real payload
/// (~150-200 KB). Revisit with a clean measurement if this is ever hit.
pub const MAX_COMMIT_PLAN_BYTES: usize = 4 * 1024 * 1024;

/// One file's staged change, as observed directly from the Git index. Not a
/// wire type: constructed by a VCS backend and consumed immediately by
/// [`ReleasePrCommitPlanV1::from_changes`] in the same process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedChangeV1 {
    pub path: String,
    pub kind: StagedChangeKindV1,
    /// The new Git file mode, for additions and modifications. `None` for a
    /// pure deletion.
    pub new_mode: Option<u32>,
    /// The new file's raw worktree bytes, for regular-file additions and
    /// modifications. `None` for a deletion and for any other mode, which is
    /// refused before any content is read.
    pub contents: Option<Vec<u8>>,
}

/// The kind of change one path underwent relative to a base commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagedChangeKindV1 {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
}

/// One file addition in a [`ReleasePrCommitPlanV1`], mapped directly to a
/// GraphQL `FileAddition` (`path`, base64 `contents`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrFileAdditionV1 {
    pub path: String,
    pub contents_base64: String,
}

/// One file deletion in a [`ReleasePrCommitPlanV1`], mapped directly to a
/// GraphQL `FileDeletion` (`path`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrFileDeletionV1 {
    pub path: String,
}

/// A closed, typed description of the exact `createCommitOnBranch` file
/// changes the executor may submit. Never contains a `.github/workflows/*`
/// path: that content is always inherited unchanged from `base_commit`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePrCommitPlanV1 {
    pub schema_version: u8,
    pub base_commit: CommitSha,
    pub message: String,
    pub additions: Vec<ReleasePrFileAdditionV1>,
    pub deletions: Vec<ReleasePrFileDeletionV1>,
    pub total_content_bytes: usize,
}

impl ReleasePrCommitPlanV1 {
    pub const SCHEMA_VERSION: u8 = 1;

    /// Builds a commit plan from a Git index diff. Fails closed on anything
    /// the forge commit API cannot faithfully express or that must never
    /// cross this boundary: non-regular file modes, renames/copies/type
    /// changes/unmerged paths, `.github/workflows/*` (and other unsafe)
    /// paths, an empty change set, or a payload over [`MAX_COMMIT_PLAN_BYTES`].
    pub fn from_changes(
        base_commit: CommitSha,
        message: String,
        changes: Vec<StagedChangeV1>,
    ) -> Result<Self, ReleasePrDecisionError> {
        if changes.is_empty() {
            return Err(ReleasePrDecisionError::EmptyCommitPlan {
                base_commit: base_commit.as_str().to_string(),
            });
        }

        let mut additions = Vec::new();
        let mut deletions = Vec::new();
        let mut total_content_bytes = 0usize;

        for change in changes {
            validate_commit_plan_path(&change.path)?;
            match change.kind {
                StagedChangeKindV1::Added | StagedChangeKindV1::Modified => {
                    let mode = change.new_mode.unwrap_or(REGULAR_FILE_MODE);
                    if mode != REGULAR_FILE_MODE {
                        return Err(ReleasePrDecisionError::UnsupportedFileMode {
                            path: change.path,
                            mode,
                        });
                    }
                    let contents = change.contents.unwrap_or_default();
                    total_content_bytes += contents.len();
                    additions.push(ReleasePrFileAdditionV1 {
                        path: change.path,
                        contents_base64: BASE64.encode(contents),
                    });
                }
                StagedChangeKindV1::Deleted => {
                    deletions.push(ReleasePrFileDeletionV1 { path: change.path });
                }
                StagedChangeKindV1::Renamed
                | StagedChangeKindV1::Copied
                | StagedChangeKindV1::TypeChanged
                | StagedChangeKindV1::Unmerged => {
                    return Err(ReleasePrDecisionError::UnsupportedChangeKind {
                        path: change.path,
                        kind: change.kind,
                    });
                }
            }
        }

        if total_content_bytes > MAX_COMMIT_PLAN_BYTES {
            return Err(ReleasePrDecisionError::CommitPlanTooLarge {
                bytes: total_content_bytes,
                limit: MAX_COMMIT_PLAN_BYTES,
            });
        }

        Ok(Self {
            schema_version: Self::SCHEMA_VERSION,
            base_commit,
            message,
            additions,
            deletions,
            total_content_bytes,
        })
    }
}

impl<'de> Deserialize<'de> for ReleasePrCommitPlanV1 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Wire {
            schema_version: u8,
            base_commit: CommitSha,
            message: String,
            additions: Vec<ReleasePrFileAdditionV1>,
            deletions: Vec<ReleasePrFileDeletionV1>,
            total_content_bytes: usize,
        }
        let wire = Wire::deserialize(deserializer)?;
        crate::release::check_schema_version::<D::Error>(
            wire.schema_version,
            Self::SCHEMA_VERSION,
            "release PR commit plan",
        )?;
        Ok(Self {
            schema_version: wire.schema_version,
            base_commit: wire.base_commit,
            message: wire.message,
            additions: wire.additions,
            deletions: wire.deletions,
            total_content_bytes: wire.total_content_bytes,
        })
    }
}

/// `callisto release-pr verify --format json` report: no persisted decision/snapshot
/// payload, only the pass/fail this subcommand exists to report.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePrVerifyReport {}

impl crate::report::Report for ReleasePrVerifyReport {
    const COMMAND: &'static str = "release-pr verify";

    fn schema_version(&self) -> u32 {
        u32::from(ReleasePrDecisionV2::SCHEMA_VERSION)
    }

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release-pr decide --format json` report: flattens [`ReleasePrDecisionV2`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePrDecideReport {
    #[serde(flatten)]
    pub decision: ReleasePrDecisionV2,
}

impl crate::report::Report for ReleasePrDecideReport {
    const COMMAND: &'static str = "release-pr decide";

    fn schema_version(&self) -> u32 {
        u32::from(ReleasePrDecisionV2::SCHEMA_VERSION)
    }

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release-pr commit-plan --format json` report (no `--out`): flattens
/// [`ReleasePrCommitPlanV1`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePrCommitPlanReport {
    #[serde(flatten)]
    pub plan: ReleasePrCommitPlanV1,
}

impl crate::report::Report for ReleasePrCommitPlanReport {
    const COMMAND: &'static str = "release-pr commit-plan";

    fn schema_version(&self) -> u32 {
        u32::from(ReleasePrCommitPlanV1::SCHEMA_VERSION)
    }

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

fn validate_commit_plan_path(path: &str) -> Result<(), ReleasePrDecisionError> {
    let forbidden = path.is_empty()
        || path.starts_with('/')
        || path.starts_with(".github/workflows/")
        || path == ".github/workflows"
        || path.starts_with(".git/")
        || path == ".git"
        || path.split('/').any(|part| part == "..")
        || path.contains('\0');
    if forbidden {
        Err(ReleasePrDecisionError::ForbiddenCommitPlanPath { path: path.to_string() })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
