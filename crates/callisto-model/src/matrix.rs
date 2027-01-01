use std::collections::BTreeMap;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Diagnostic, Report};

/// Top-level report output from `callisto matrix --format json`.
///
/// `platform_targets` is keyed by each package's `ecosystem/name` identity, so a Cargo crate and an npm package
/// sharing a name never collide on one entry. BTreeMap orders the keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MatrixReport {
    pub schema_version: u32,
    pub platform_targets: BTreeMap<String, PlatformTargetGroup>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
}

impl Report for MatrixReport {
    const COMMAND: &'static str = "matrix";

    fn schema_version(&self) -> u32 {
        self.schema_version
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// One package's build target group: napi, maturin, or cargo `[[release.artifact]]`
/// binaries -- never more than one (see GraphError::ConflictingPlatformTargetSources).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlatformTargetGroup {
    pub kind: PlatformTargetKind,
    /// Sorted ascending by triple string before serialization.
    pub targets: Vec<PlatformTarget>,
}

/// Deliberately omits a DotnetAot variant; out of scope for this spec.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PlatformTargetKind {
    Napi,
    Maturin,
    /// A cargo binary configured as a `[[release.artifact]]`.
    Cargo,
}

impl PlatformTargetKind {
    /// Where targets of this kind are declared, for messages.
    pub fn declared_in(self) -> &'static str {
        match self {
            PlatformTargetKind::Napi => "napi.targets",
            PlatformTargetKind::Maturin => "[tool.maturin].targets",
            PlatformTargetKind::Cargo => "[[release.artifact]]",
        }
    }
}

impl fmt::Display for PlatformTargetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PlatformTargetKind::Napi => "napi",
            PlatformTargetKind::Maturin => "maturin",
            PlatformTargetKind::Cargo => "cargo",
        })
    }
}

/// One platform build target within a PlatformTargetGroup. No `rid` field
/// (napi/maturin only, no dotnet-aot).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlatformTarget {
    pub triple: String,
    pub host_runner: String,
    pub use_cross: bool,
    /// For a cargo `[[release.artifact]]` entry, its configured asset name.
    pub artifact_name: String,
    /// Workspace-root-relative.
    pub package_dir: String,
    pub package_name: String,
    /// napi: the addon crate's workspace-relative `Cargo.toml` when it is not in `package_dir`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<String>,
}

#[cfg(test)]
mod tests;
