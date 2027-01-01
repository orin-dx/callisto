use serde::{Deserialize, Serialize};

use schemars::JsonSchema;

use super::{ArtifactManifestV1, ReleaseIntentV1, ReleasePackageId, ReleaseReceiptV1};
use crate::{CommitSha, Version};

/// `callisto release --format json` report: flattens [`ReleaseReceiptV1`] so its own
/// fields reach stdout unchanged, through the one envelope every command shares.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseReport {
    #[serde(flatten)]
    pub receipt: ReleaseReceiptV1,
}

impl crate::report::Report for ReleaseReport {
    const COMMAND: &'static str = "release";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release`/`callisto release --dry-run --format json` report when no package
/// has an unreleased version.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNothingReport {
    pub nothing_to_release: bool,
}

impl crate::report::Report for ReleaseNothingReport {
    const COMMAND: &'static str = "release";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release --dry-run --format json` report when a release is planned: same
/// intent-plus-diagnostics shape as [`ReleasePlanReport`], under `release`'s own `command`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseDryRunReport {
    #[serde(flatten)]
    pub intent: ReleaseIntentV1,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<crate::Diagnostic>,
}

impl crate::report::Report for ReleaseDryRunReport {
    const COMMAND: &'static str = "release";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &self.diagnostics
    }
}

/// `callisto release execute --format json` report: same payload shape as
/// [`ReleaseReport`], under `release execute`'s own `command` value.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseExecuteReport {
    #[serde(flatten)]
    pub receipt: ReleaseReceiptV1,
}

impl crate::report::Report for ReleaseExecuteReport {
    const COMMAND: &'static str = "release execute";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `release plan` JSON report: the intent plus derivation diagnostics, which the intent file never carries.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePlanReport {
    #[serde(flatten)]
    pub intent: ReleaseIntentV1,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<crate::Diagnostic>,
}

impl crate::report::Report for ReleasePlanReport {
    const COMMAND: &'static str = "release plan";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &self.diagnostics
    }
}

/// `callisto release artifact-manifest --format json` report: flattens [`ArtifactManifestV1`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseArtifactManifestReport {
    #[serde(flatten)]
    pub manifest: ArtifactManifestV1,
}

impl crate::report::Report for ReleaseArtifactManifestReport {
    const COMMAND: &'static str = "release artifact-manifest";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release pending --format json` report: merged release commits whose release did not finish.
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePendingReport {
    pub commits: Vec<PendingReleaseCommit>,
}

/// A merged release commit whose release did not finish.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingReleaseCommit {
    /// The release commit: the source to release.
    pub source: CommitSha,
    pub packages: Vec<PendingReleasePackage>,
    /// What the release should have produced and did not: tags, and GitHub releases that are missing or still drafts.
    pub missing: Vec<String>,
}

/// A package and the version its release commit releases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingReleasePackage {
    pub package: ReleasePackageId,
    pub version: Version,
}

impl crate::report::Report for ReleasePendingReport {
    const COMMAND: &'static str = "release pending";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release build-python --format json` report: the distributions built.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseBuildPythonReport {
    pub built: Vec<String>,
}

impl crate::report::Report for ReleaseBuildPythonReport {
    const COMMAND: &'static str = "release build-python";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release package-cargo --format json` report: the crates packaged.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePackageCargoReport {
    pub built: Vec<String>,
}

impl crate::report::Report for ReleasePackageCargoReport {
    const COMMAND: &'static str = "release package-cargo";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

/// `callisto release pack-npm --format json` report: the npm packages packed.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePackNpmReport {
    pub built: Vec<String>,
}

impl crate::report::Report for ReleasePackNpmReport {
    const COMMAND: &'static str = "release pack-npm";

    fn diagnostics(&self) -> &[crate::Diagnostic] {
        &[]
    }
}

#[cfg(test)]
mod tests;
