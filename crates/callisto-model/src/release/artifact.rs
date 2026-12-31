use std::cmp::Ordering;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use super::{
    version_ord_key, ArtifactDigest, GitHubAttestationPolicyV1, GitHubRepository, IntentDigest, ReleaseIntentV1,
    ReleaseOperationRole, ReleasePackageId, SourceIdentity,
};
use crate::{
    is_pypi_sdist, is_pypi_wheel, npm_tarball_filename, pypi_dist_belongs_to, CommitSha, Ecosystem, Version,
    VersionGrammar,
};

/// Exact binary asset declaration authorized by a durable release intent.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactSlotId {
    package: ReleasePackageId,
    version: Version,
    platform: String,
    asset_name: String,
    pub attestation_policy: GitHubAttestationPolicyV1,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArtifactSlotIdWire {
    package: ReleasePackageId,
    version: String,
    platform: String,
    asset_name: String,
    attestation_policy: GitHubAttestationPolicyV1,
}

impl<'de> Deserialize<'de> for ArtifactSlotId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ArtifactSlotIdWire::deserialize(deserializer)?;
        let version =
            Version::parse_for_ecosystem(&wire.version, wire.package.ecosystem()).map_err(serde::de::Error::custom)?;
        Self::with_policy(
            wire.package,
            version,
            wire.platform,
            wire.asset_name,
            wire.attestation_policy,
        )
        .map_err(serde::de::Error::custom)
    }
}

impl ArtifactSlotId {
    pub fn new(
        package: ReleasePackageId,
        version: Version,
        platform: impl Into<String>,
        asset_name: impl Into<String>,
        repository: GitHubRepository,
        workflow_path: impl Into<String>,
        workflow_commit: CommitSha,
    ) -> Result<Self, ArtifactSlotError> {
        let policy = GitHubAttestationPolicyV1::new(repository, workflow_path, workflow_commit)?;
        Self::with_policy(package, version, platform.into(), asset_name.into(), policy)
    }

    fn with_policy(
        package: ReleasePackageId,
        version: Version,
        platform: String,
        asset_name: String,
        attestation_policy: GitHubAttestationPolicyV1,
    ) -> Result<Self, ArtifactSlotError> {
        package
            .check_version(&version)
            .map_err(|source| ArtifactSlotError::ForeignVersion {
                package: package.clone(),
                source,
            })?;
        if !is_safe_artifact_component(&platform) || !is_safe_artifact_component(&asset_name) {
            return Err(ArtifactSlotError::UnsafeSlotComponent);
        }
        Ok(Self {
            package,
            version,
            platform,
            asset_name,
            attestation_policy,
        })
    }

    pub fn package(&self) -> &ReleasePackageId {
        &self.package
    }

    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn platform(&self) -> &str {
        &self.platform
    }

    pub fn asset_name(&self) -> &str {
        &self.asset_name
    }
}

impl PartialOrd for ArtifactSlotId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// `version` goes through `version_ord_key`, not bare `render()`, to keep `a.cmp(b) == Equal` iff `a == b`.
impl Ord for ArtifactSlotId {
    fn cmp(&self, other: &Self) -> Ordering {
        (
            &self.package,
            version_ord_key(&self.version),
            &self.platform,
            &self.asset_name,
            &self.attestation_policy.repository,
            self.attestation_policy.workflow_path(),
            &self.attestation_policy.workflow_commit,
        )
            .cmp(&(
                &other.package,
                version_ord_key(&other.version),
                &other.platform,
                &other.asset_name,
                &other.attestation_policy.repository,
                other.attestation_policy.workflow_path(),
                &other.attestation_policy.workflow_commit,
            ))
    }
}

pub fn is_safe_artifact_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.contains("..")
        // `.` names the directory being joined, not a file in it.
        && value != "."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Credential-free GitHub attestation policy and verified provenance facts.
///
/// `source_commit` is the source digest GitHub records for the workflow run:
/// the coordinator revision that executed the attestation action. The release
/// source is separately bound by `ArtifactManifestV1::source_commit` and the
/// immutable intent, because recovery intentionally builds an older release
/// checkout with current coordinator workflow code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitHubArtifactAttestationV1 {
    pub repository: GitHubRepository,
    pub workflow_path: String,
    pub workflow_commit: CommitSha,
    pub subject_digest: ArtifactDigest,
    pub source_commit: CommitSha,
}

/// One exact built asset and its verified provenance binding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactManifestEntryV1 {
    pub slot: ArtifactSlotId,
    pub digest: ArtifactDigest,
    pub byte_length: u64,
    pub attestation: GitHubArtifactAttestationV1,
}

/// One built Python distribution file, sealed by its digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DistributionFileV1 {
    pub filename: String,
    pub digest: ArtifactDigest,
    pub byte_length: u64,
}

/// The files one credential-free build produced for one release: a Python sdist and wheels, or one npm tarball.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DistributionSetV1 {
    pub package: ReleasePackageId,
    pub version: String,
    pub files: Vec<DistributionFileV1>,
}

impl DistributionSetV1 {
    fn key(&self) -> (&ReleasePackageId, &str) {
        (&self.package, &self.version)
    }
}

/// Typed build output bound to one durable intent and source commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArtifactManifestV1 {
    pub schema_version: u8,
    pub intent_digest: IntentDigest,
    pub source_commit: CommitSha,
    pub entries: Vec<ArtifactManifestEntryV1>,
    /// Sealed file sets: per ecosystem (Python, npm), empty or one per registry publish of the intent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distributions: Vec<DistributionSetV1>,
}

impl ArtifactManifestV1 {
    pub const SCHEMA_VERSION: u8 = 1;

    pub fn new(intent: &ReleaseIntentV1, entries: Vec<ArtifactManifestEntryV1>) -> Result<Self, ArtifactManifestError> {
        Self::with_distributions(intent, entries, Vec::new())
    }

    pub fn with_distributions(
        intent: &ReleaseIntentV1,
        mut entries: Vec<ArtifactManifestEntryV1>,
        mut distributions: Vec<DistributionSetV1>,
    ) -> Result<Self, ArtifactManifestError> {
        let SourceIdentity::GitCommit { sha } = intent.snapshot().source();
        entries.sort_by(|left, right| left.slot.cmp(&right.slot));
        if entries.windows(2).any(|pair| pair[0].slot == pair[1].slot) {
            return Err(ArtifactManifestError::DuplicateSlot);
        }
        let expected = intent.artifact_slots();
        if entries.iter().map(|entry| &entry.slot).ne(expected.iter()) {
            return Err(ArtifactManifestError::MismatchedSlotRoster);
        }
        if entries.iter().any(|entry| {
            entry.digest != entry.attestation.subject_digest
                || entry.attestation.source_commit != entry.slot.attestation_policy.workflow_commit
                || entry.attestation.repository != entry.slot.attestation_policy.repository
                || entry.attestation.workflow_path != entry.slot.attestation_policy.workflow_path()
                || entry.attestation.workflow_commit != entry.slot.attestation_policy.workflow_commit
        }) {
            return Err(ArtifactManifestError::MismatchedAttestation);
        }
        distributions.sort_by(|left, right| left.key().cmp(&right.key()));
        for set in &mut distributions {
            set.files.sort_by(|left, right| left.filename.cmp(&right.filename));
        }
        validate_distributions(intent, &entries, &distributions)?;
        Ok(Self {
            schema_version: Self::SCHEMA_VERSION,
            intent_digest: intent.digest().clone(),
            source_commit: sha.clone(),
            entries,
            distributions,
        })
    }

    /// Hashes the canonical serialized manifest transported from build to
    /// execution. Its entry roster was canonicalized by [`Self::new`].
    pub fn digest(&self) -> ArtifactDigest {
        ArtifactDigest::from_bytes(serde_json::to_vec(self).expect("artifact manifest serializes"))
    }

    pub fn validate_for_intent(&self, intent: &ReleaseIntentV1) -> Result<(), ArtifactManifestError> {
        if self.schema_version != Self::SCHEMA_VERSION || self.intent_digest != *intent.digest() {
            return Err(ArtifactManifestError::MismatchedIntent);
        }
        let SourceIdentity::GitCommit { sha } = intent.snapshot().source();
        if sha != &self.source_commit {
            return Err(ArtifactManifestError::MismatchedSourceCommit);
        }
        Self::with_distributions(intent, self.entries.clone(), self.distributions.clone()).map(|_| ())
    }
}

/// The versions the intent publishes to a Python registry.
pub fn python_publishes(intent: &ReleaseIntentV1) -> Vec<(&ReleasePackageId, String)> {
    let mut publishes: Vec<_> = intent
        .operations()
        .iter()
        .map(|operation| operation.id())
        .filter(|id| id.package.ecosystem() == Ecosystem::Pypi)
        .filter(|id| matches!(id.role, ReleaseOperationRole::RegistryPublish { .. }))
        .map(|id| (&id.package, id.version.render().to_string()))
        .collect();
    publishes.sort();
    publishes.dedup();
    publishes
}

/// The versions the intent publishes to a Cargo registry.
pub fn cargo_publishes(intent: &ReleaseIntentV1) -> Vec<(&ReleasePackageId, String)> {
    let mut publishes: Vec<_> = intent
        .operations()
        .iter()
        .map(|operation| operation.id())
        .filter(|id| id.package.ecosystem() == Ecosystem::Cargo)
        .filter(|id| matches!(id.role, ReleaseOperationRole::RegistryPublish { .. }))
        .map(|id| (&id.package, id.version.render().to_string()))
        .collect();
    publishes.sort();
    publishes.dedup();
    publishes
}

/// The versions the intent publishes to an npm registry, keyed by the npm package each publish uploads: the package of
/// a registry publish, or the platform package of a platform publish.
pub fn npm_publishes(intent: &ReleaseIntentV1) -> Vec<(&ReleasePackageId, String)> {
    let mut publishes: Vec<_> = intent
        .operations()
        .iter()
        .map(|operation| operation.id())
        .filter_map(|id| {
            let published = match &id.role {
                ReleaseOperationRole::RegistryPublish { .. } if id.package.ecosystem() == Ecosystem::Npm => &id.package,
                ReleaseOperationRole::PlatformPublish { platform, .. } => platform.name(),
                ReleaseOperationRole::RegistryPublish { .. }
                | ReleaseOperationRole::Tag
                | ReleaseOperationRole::ForgeRelease
                | ReleaseOperationRole::ArtifactUpload { .. }
                | ReleaseOperationRole::ForgePublish => return None,
            };
            Some((published, id.version.render().to_string()))
        })
        .collect();
    publishes.sort();
    publishes.dedup();
    publishes
}

/// Whether the intent has a publish whose files a build job seals: a Python or an npm publish.
pub fn has_sealable_publishes(intent: &ReleaseIntentV1) -> bool {
    !python_publishes(intent).is_empty() || !npm_publishes(intent).is_empty()
}

/// Sealed sets are all or none per ecosystem: each one belongs to a publish of the intent and carries the files that
/// ecosystem publishes (a wheel and an sdist, or one tarball).
fn validate_distributions(
    intent: &ReleaseIntentV1,
    entries: &[ArtifactManifestEntryV1],
    distributions: &[DistributionSetV1],
) -> Result<(), ArtifactManifestError> {
    if distributions.is_empty() {
        return Ok(());
    }
    if distributions.windows(2).any(|pair| pair[0].key() == pair[1].key()) {
        return Err(ArtifactManifestError::DuplicateDistributionSet);
    }
    let sealed = |ecosystem: Ecosystem| {
        distributions
            .iter()
            .filter(move |set| set.package.ecosystem() == ecosystem)
            .map(|set| (set.package.clone(), set.version.clone()))
            .collect::<Vec<_>>()
    };
    let owned_roster = |publishes: Vec<(&ReleasePackageId, String)>| {
        publishes
            .into_iter()
            .map(|(package, version)| (package.clone(), version))
            .collect::<Vec<_>>()
    };
    let (python, npm) = (sealed(Ecosystem::Pypi), sealed(Ecosystem::Npm));
    let roster_matches = python.is_empty() || python == owned_roster(python_publishes(intent));
    let roster_matches = roster_matches && (npm.is_empty() || npm == owned_roster(npm_publishes(intent)));
    if python.len() + npm.len() != distributions.len() || !roster_matches {
        return Err(ArtifactManifestError::MismatchedDistributionRoster);
    }
    let mut names: Vec<&str> = entries.iter().map(|entry| entry.slot.asset_name.as_str()).collect();
    for set in distributions {
        let files = || set.files.iter().map(|file| file.filename.as_str());
        if files().any(|name| !is_safe_artifact_component(name)) {
            return Err(ArtifactManifestError::UnsafeDistributionFile);
        }
        match set.package.ecosystem() {
            // The roster check above already rejected a Cargo set.
            Ecosystem::Cargo => return Err(ArtifactManifestError::MismatchedDistributionRoster),
            Ecosystem::Npm => validate_npm_set(set)?,
            Ecosystem::Pypi => {
                if !files().any(is_pypi_wheel) || !files().any(is_pypi_sdist) {
                    return Err(ArtifactManifestError::IncompleteDistributionSet);
                }
                let owned = Version::parse(&set.version, VersionGrammar::Pep440)
                    .is_ok_and(|version| files().all(|name| pypi_dist_belongs_to(name, set.package.name(), &version)));
                if !owned {
                    return Err(ArtifactManifestError::ForeignDistributionFile);
                }
            }
        }
        names.extend(files());
    }
    names.sort_unstable();
    if names.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(ArtifactManifestError::DuplicateDistributionFile);
    }
    Ok(())
}

/// An npm set is exactly the one tarball npm names for the package and version.
fn validate_npm_set(set: &DistributionSetV1) -> Result<(), ArtifactManifestError> {
    let [file] = set.files.as_slice() else {
        return Err(ArtifactManifestError::IncompleteDistributionSet);
    };
    let named = Version::parse_for_ecosystem(&set.version, Ecosystem::Npm)
        .is_ok_and(|version| file.filename == npm_tarball_filename(set.package.name(), &version));
    if named {
        Ok(())
    } else {
        Err(ArtifactManifestError::ForeignDistributionFile)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ArtifactSlotError {
    #[error("artifact slot platform and asset name must be safe relative identifiers")]
    UnsafeSlotComponent,
    #[error("artifact slot for {package}: {source}")]
    ForeignVersion {
        package: ReleasePackageId,
        source: crate::VersionParseError,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ArtifactManifestError {
    #[error("artifact manifest repeats an artifact slot")]
    DuplicateSlot,
    #[error("artifact manifest slot roster differs from the intent")]
    MismatchedSlotRoster,
    #[error("artifact attestation does not bind its exact bytes and intent source commit")]
    MismatchedAttestation,
    #[error("artifact manifest is bound to a different intent or schema")]
    MismatchedIntent,
    #[error("artifact manifest source commit differs from the intent release source")]
    MismatchedSourceCommit,
    #[error("artifact manifest repeats a sealed file set")]
    DuplicateDistributionSet,
    #[error("artifact manifest file sets differ from the intent's publishes")]
    MismatchedDistributionRoster,
    #[error("a sealed file set needs a wheel and an sdist (Python) or exactly one tarball (npm)")]
    IncompleteDistributionSet,
    #[error("a sealed file name must be a safe relative identifier")]
    UnsafeDistributionFile,
    #[error("a sealed file is not a distribution of its file set's package and version")]
    ForeignDistributionFile,
    #[error("artifact manifest names one file twice across its assets and file sets")]
    DuplicateDistributionFile,
}

#[cfg(test)]
mod tests;
