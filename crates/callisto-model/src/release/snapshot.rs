use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{CanonicalTranscript, ReleasePackageId, SemanticInputDigest};
use crate::CommitSha;

/// The durable source identity used to bind an approved release intent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum SourceIdentity {
    GitCommit { sha: CommitSha },
}

impl SourceIdentity {
    pub fn git_commit(raw_sha: impl AsRef<str>) -> Result<Self, crate::ModelError> {
        Ok(Self::GitCommit {
            sha: CommitSha::parse(raw_sha.as_ref())?,
        })
    }
}

/// A closed semantic projection for one exact package in a release intent.
///
/// The model never accepts caller-defined component names: adding a durable
/// input must add a typed field and update the transcript below. This makes
/// the schema itself the inventory of release-authorizing inputs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleasePackageInputV1 {
    pub package: ReleasePackageId,
    pub fingerprint: SemanticInputDigest,
}

/// The versioned semantic input projection built and compared by callisto-graph.
///
/// This model deliberately stores only typed, already-derived fingerprints.
/// Graph owns the projection and never puts raw endpoints, credentials,
/// command lines, or environment values here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(
    try_from = "ReleaseInputSnapshotV1Wire",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub struct ReleaseInputSnapshotV1 {
    schema_version: u8,
    source: SourceIdentity,
    packages: Vec<ReleasePackageInputV1>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ReleaseInputSnapshotV1Wire {
    schema_version: u8,
    source: SourceIdentity,
    packages: Vec<ReleasePackageInputV1>,
}

impl TryFrom<ReleaseInputSnapshotV1Wire> for ReleaseInputSnapshotV1 {
    type Error = ReleaseInputSnapshotError;

    /// Accepts only what `new` would build: this schema version, one input per package, sorted.
    fn try_from(wire: ReleaseInputSnapshotV1Wire) -> Result<Self, Self::Error> {
        if wire.schema_version != Self::SCHEMA_VERSION {
            return Err(ReleaseInputSnapshotError::UnsupportedSchemaVersion {
                found: wire.schema_version,
            });
        }
        if wire.packages.windows(2).any(|pair| pair[0].package >= pair[1].package) {
            return Err(ReleaseInputSnapshotError::NotCanonical);
        }
        Self::new(wire.source, wire.packages)
    }
}

impl ReleaseInputSnapshotV1 {
    pub const SCHEMA_VERSION: u8 = 1;

    pub fn new(
        source: SourceIdentity,
        mut packages: Vec<ReleasePackageInputV1>,
    ) -> Result<Self, ReleaseInputSnapshotError> {
        packages.sort();
        if packages.windows(2).any(|pair| pair[0].package == pair[1].package) {
            return Err(ReleaseInputSnapshotError::DuplicatePackage);
        }
        Ok(Self {
            schema_version: Self::SCHEMA_VERSION,
            source,
            packages,
        })
    }

    pub fn schema_version(&self) -> u8 {
        self.schema_version
    }

    pub fn source(&self) -> &SourceIdentity {
        &self.source
    }

    /// The package inputs, sorted, one per package.
    pub fn packages(&self) -> &[ReleasePackageInputV1] {
        &self.packages
    }

    pub fn digest(&self) -> SemanticInputDigest {
        let mut transcript = CanonicalTranscript::semantic_input_v1();
        transcript.push_bytes("schema", [self.schema_version]);
        let SourceIdentity::GitCommit { sha } = &self.source;
        transcript.push_str("source.git", sha.as_str());
        for package in &self.packages {
            transcript.push_str("package", &package.package.to_string());
            transcript.push_str("package.fingerprint", package.fingerprint.as_str());
        }
        SemanticInputDigest::from_transcript(&transcript)
    }
}

/// Errors in a typed semantic input snapshot.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseInputSnapshotError {
    #[error("release input snapshot repeats a package")]
    DuplicatePackage,
    #[error("release input snapshot packages are not one per package in sorted order")]
    NotCanonical,
    #[error("unsupported release input snapshot schema version {found}")]
    UnsupportedSchemaVersion { found: u8 },
}

#[cfg(test)]
mod tests;
