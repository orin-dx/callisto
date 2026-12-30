use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{ConfigKey, DepKind, Diagnostic, GroupName, PackageId, ReleaseTrigger, Severity, TagName, Version};

pub const SCHEMA_VERSION: u32 = 1;

/// The schema version of the status, version, snapshot and matrix reports, whose package ids are always
/// `ecosystem/name`.
pub const PACKAGE_REPORT_SCHEMA_VERSION: u32 = 3;

/// Trait for all structured JSON report payloads.
pub trait Report: Serialize + Send + Sync + 'static {
    const COMMAND: &'static str;

    /// The stdout envelope's `schemaVersion`; never the version of a file the command writes.
    fn schema_version(&self) -> u32 {
        SCHEMA_VERSION
    }

    fn diagnostics(&self) -> &[Diagnostic];
}

/// Version report output from `callisto version --format json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct VersionReport {
    pub schema_version: u32,
    pub bumps: Vec<BumpRecord>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lockfile_refresh_results: Option<Vec<LockfileRefreshResult>>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

impl Report for VersionReport {
    const COMMAND: &'static str = "version";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BumpRecord {
    pub package: PackageId,
    pub from: Version,
    pub to: Version,
    pub severity: Severity,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governed_by: Option<ConfigKey>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<BumpReason>,
}

// `V` is the cascade target: a `Version` while planning, its rendered text where read back without its ecosystem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[schemars(rename = "BumpReason")]
pub enum BumpReason<V = Version> {
    Changeset {
        changesets: Vec<String>,
    },
    Inference {
        commits: usize,
        remapped: bool,
    },
    FixedGroupUnion {
        group: GroupName,
    },
    LinkedGroupUnion {
        group: GroupName,
    },
    Cascade {
        via: PackageId,
        dep_kind: DepKind,
        spec: String,
        dependency_to: V,
    },
    PeerEscalation {
        via: PackageId,
        spec: String,
    },
    PreRelease {
        tag: String,
    },
    NewGroupMember {
        group: GroupName,
    },
}

impl BumpReason {
    /// The same reason with the cascade target rendered, for a surface that only displays it.
    pub fn with_rendered_versions(self) -> BumpReason<String> {
        match self {
            Self::Changeset { changesets } => BumpReason::Changeset { changesets },
            Self::Inference { commits, remapped } => BumpReason::Inference { commits, remapped },
            Self::FixedGroupUnion { group } => BumpReason::FixedGroupUnion { group },
            Self::LinkedGroupUnion { group } => BumpReason::LinkedGroupUnion { group },
            Self::Cascade {
                via,
                dep_kind,
                spec,
                dependency_to,
            } => BumpReason::Cascade {
                via,
                dep_kind,
                spec,
                dependency_to: dependency_to.render().to_owned(),
            },
            Self::PeerEscalation { via, spec } => BumpReason::PeerEscalation { via, spec },
            Self::PreRelease { tag } => BumpReason::PreRelease { tag },
            Self::NewGroupMember { group } => BumpReason::NewGroupMember { group },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LockfileRefreshResult {
    pub filename: PathBuf,
    pub refresh_command: String,
}

/// Status report output from `callisto status --format json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusReport {
    pub schema_version: u32,
    /// Mandatory — the field the Action's mode dispatch reads.
    /// Always serialized, never omitted, even when `false`.
    pub has_changesets: bool,
    /// Count of packages with a planned bump (`StatusPackageRecord.pending_severity.is_some()`),
    /// i.e. post-cascade/fixed/linked-group -- unlike `has_changesets`, which only reflects
    /// changeset files directly naming a package. `status --check` gates on errors only, so this field is
    /// how a script detects pending state. Always serialized, even when `0`.
    pub pending: u32,
    pub packages: Vec<StatusPackageRecord>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

impl Report for StatusReport {
    const COMMAND: &'static str = "status";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StatusPackageRecord {
    pub package: PackageId,
    pub current_version: Version,

    pub last_tag: Option<TagName>,

    pub last_released_version: Option<Version>,

    pub pending_severity: Option<Severity>,

    /// Mandatory, always serialized — empty-changeset validation and
    /// `changed_since_last_tag` consumers depend on this being present even
    /// when `false`.
    pub changed_since_last_tag: bool,

    pub release_trigger: ReleaseTrigger,

    pub pending_changesets: Vec<String>,
}

#[cfg(test)]
mod tests;

/// Snapshot report output from `callisto snapshot --format json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotReport {
    pub schema_version: u32,
    pub snapshot_tag: String,
    pub bumps: Vec<BumpRecord>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

impl Report for SnapshotReport {
    const COMMAND: &'static str = "snapshot";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// Compose PR body report output from `callisto compose-pr-body --format json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ComposePrBodyReport {
    pub schema_version: u32,
    /// The composed PR body. Wire key is `body`
    /// (not `prBody`).
    ///
    /// NOTE: the original spec also documented a `metadata:
    /// PrBodyMetadata` field. It is intentionally not present on this
    /// struct yet -- see the `compose_pr_body_report_json_uses_body_key_not_pr_body`
    /// test doc comment for why.
    pub body: String,

    /// Every label Callisto manages on the release PR, each marked with whether it belongs on the PR now. A caller adds
    /// the applied ones and removes the others, so it needs no list of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<PrLabel>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

/// A label Callisto manages on the release PR.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PrLabel {
    pub name: String,
    /// Six hex digits, no `#`, used when the label has to be created.
    pub color: String,
    pub description: String,
    pub applied: bool,
}

impl Report for ComposePrBodyReport {
    const COMMAND: &'static str = "compose-pr-body";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// Report output from `callisto add --format json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddReport {
    pub schema_version: u32,
    /// Workspace-relative path of the changeset file written, or that would
    /// be written under `--dry-run`.
    pub path: String,
    /// The changeset's Markdown content. Present only under `--dry-run`,
    /// where nothing is written to disk and this is the only way to see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

impl Report for AddReport {
    const COMMAND: &'static str = "add";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// Report output from `callisto pre enter`/`callisto pre exit --format json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreReport {
    pub schema_version: u32,
    /// `"pre"` after `enter`, `"exit"` after `exit`.
    pub mode: String,
    pub tag: String,
    /// Workspace-relative path of `.changeset/pre.json`. Present only under
    /// `--dry-run`, alongside `content`, since a real run's path is already
    /// implied by the fixed `.changeset/pre.json` location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

impl Report for PreReport {
    const COMMAND: &'static str = "pre";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// Init report output from `callisto init --format json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitReport {
    pub schema_version: u32,
    /// `true` when init wrote its files; `false` under `--dry-run` or when the write was declined.
    pub initialized: bool,
    pub config_path: PathBuf,
    /// The `callisto.toml` content: written, proposed, or already present when only the workflow is added.
    pub config: String,
    /// Every file init wrote, or would write under `--dry-run`: `config_path`, `.changeset/README.md`
    /// unless it already existed, and the release workflow when one was generated. Only the workflow when an
    /// initialized workspace adds one; empty when the write was declined.
    pub files: Vec<PathBuf>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

impl Report for InitReport {
    const COMMAND: &'static str = "init";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}
