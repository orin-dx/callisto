use std::cmp::Ordering;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use super::{version_ord_key, ArtifactSlotId, RegistryBindingDigest, ReleasePackageId};
use crate::{Ecosystem, RegistryKey, Version};

/// A credential-free identity for one configured registry binding.
///
/// This is intentionally not a URL. `registry_key` says which configured
/// target was selected, while `binding_digest` commits to the graph-normalized
/// target that will receive the effect. Durable intents never retain the raw
/// endpoint, credentials, query parameters, or fragments.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "RegistryBindingIdWire", rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistryBindingId {
    registry_key: RegistryKey,
    binding_digest: RegistryBindingDigest,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegistryBindingIdWire {
    registry_key: String,
    binding_digest: RegistryBindingDigest,
}

impl TryFrom<RegistryBindingIdWire> for RegistryBindingId {
    type Error = ReleaseOperationError;

    fn try_from(wire: RegistryBindingIdWire) -> Result<Self, Self::Error> {
        Self::new(wire.registry_key, wire.binding_digest)
    }
}

impl RegistryBindingId {
    /// Builds an exact, validated registry binding identity.
    pub fn new(
        registry_key: impl Into<String>,
        binding_digest: RegistryBindingDigest,
    ) -> Result<Self, ReleaseOperationError> {
        Ok(Self {
            registry_key: validated_registry_key(registry_key.into())?,
            binding_digest,
        })
    }

    /// Returns the logical configured registry key, never an endpoint.
    pub fn registry_key(&self) -> &RegistryKey {
        &self.registry_key
    }

    /// Returns the commitment to the normalized registry binding.
    pub fn binding_digest(&self) -> &RegistryBindingDigest {
        &self.binding_digest
    }
}

/// A release operation's explicit role.
///
/// `PartialOrd`/`Ord` are derived rather than hand-maintained: every variant's
/// field types are already `Ord` (`RegistryBindingId`, `ArtifactSlotId`), so the
/// derived impl folds in every field of every variant -- including
/// `ArtifactSlotId::attestation_policy` -- consistently with the derived `Eq`,
/// and stays correct if a role variant ever gains a field.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(
    try_from = "ReleaseOperationRoleWire",
    rename_all = "camelCase",
    tag = "kind",
    deny_unknown_fields
)]
pub enum ReleaseOperationRole {
    RegistryPublish {
        #[serde(flatten)]
        registry: RegistryBindingId,
    },
    Tag,
    /// Creates the GitHub Release as a draft. Publication is a separate role.
    ForgeRelease,
    ArtifactUpload {
        slot: ArtifactSlotId,
    },
    /// Publishes the draft created by [`Self::ForgeRelease`], only after every
    /// artifact upload of that release has been confirmed.
    ForgePublish,
    /// Publishes one npm platform package of the operation's
    /// owning package, by directory. It is not a package of its own, so it has
    /// no tag, forge release, or decision entry.
    PlatformPublish {
        #[serde(flatten)]
        registry: RegistryBindingId,
        platform: PlatformPackageV1,
    },
}

/// The npm platform package a [`ReleaseOperationRole::PlatformPublish`] publishes:
/// its own npm name and its workspace-relative directory.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "PlatformPackageV1Wire", rename_all = "camelCase", deny_unknown_fields)]
pub struct PlatformPackageV1 {
    name: ReleasePackageId,
    directory: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlatformPackageV1Wire {
    name: ReleasePackageId,
    directory: String,
}

impl TryFrom<PlatformPackageV1Wire> for PlatformPackageV1 {
    type Error = ReleaseOperationError;

    fn try_from(wire: PlatformPackageV1Wire) -> Result<Self, Self::Error> {
        Self::new(wire.name, wire.directory)
    }
}

impl PlatformPackageV1 {
    /// An npm package name and a relative, forward-slash directory with no `..`
    /// component and no leading `-`, so it can be passed to a client as a path.
    pub fn new(name: ReleasePackageId, directory: impl Into<String>) -> Result<Self, ReleaseOperationError> {
        let directory = directory.into();
        let safe_directory = !directory.is_empty()
            && !directory.starts_with(['/', '-'])
            && directory
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..")
            && directory
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b'@'));
        if name.ecosystem() != Ecosystem::Npm || !safe_directory {
            return Err(ReleaseOperationError::UnsafePlatformPackage);
        }
        Ok(Self { name, directory })
    }

    pub fn name(&self) -> &ReleasePackageId {
        &self.name
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
enum ReleaseOperationRoleWire {
    RegistryPublish {
        #[serde(rename = "registryKey")]
        registry_key: String,
        #[serde(rename = "bindingDigest")]
        binding_digest: RegistryBindingDigest,
    },
    Tag,
    ForgeRelease,
    ArtifactUpload {
        slot: ArtifactSlotId,
    },
    ForgePublish,
    PlatformPublish {
        #[serde(rename = "registryKey")]
        registry_key: String,
        #[serde(rename = "bindingDigest")]
        binding_digest: RegistryBindingDigest,
        platform: PlatformPackageV1,
    },
}

impl TryFrom<ReleaseOperationRoleWire> for ReleaseOperationRole {
    type Error = ReleaseOperationError;

    fn try_from(wire: ReleaseOperationRoleWire) -> Result<Self, Self::Error> {
        Ok(match wire {
            ReleaseOperationRoleWire::RegistryPublish {
                registry_key,
                binding_digest,
            } => Self::RegistryPublish {
                registry: RegistryBindingId::new(registry_key, binding_digest)?,
            },
            ReleaseOperationRoleWire::Tag => Self::Tag,
            ReleaseOperationRoleWire::ForgeRelease => Self::ForgeRelease,
            ReleaseOperationRoleWire::ArtifactUpload { slot } => Self::ArtifactUpload { slot },
            ReleaseOperationRoleWire::ForgePublish => Self::ForgePublish,
            ReleaseOperationRoleWire::PlatformPublish {
                registry_key,
                binding_digest,
                platform,
            } => Self::PlatformPublish {
                registry: RegistryBindingId::new(registry_key, binding_digest)?,
                platform,
            },
        })
    }
}

impl ReleaseOperationRole {
    pub(super) fn artifact_slot(&self) -> Option<&ArtifactSlotId> {
        match self {
            Self::ArtifactUpload { slot } => Some(slot),
            Self::RegistryPublish { .. }
            | Self::Tag
            | Self::ForgeRelease
            | Self::ForgePublish
            | Self::PlatformPublish { .. } => None,
        }
    }
}

/// Exact identity for one durable release operation.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseOperationId {
    pub package: ReleasePackageId,
    pub role: ReleaseOperationRole,
    pub version: Version,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReleaseOperationIdWire {
    package: ReleasePackageId,
    role: ReleaseOperationRole,
    version: String,
}

impl<'de> Deserialize<'de> for ReleaseOperationId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ReleaseOperationIdWire::deserialize(deserializer)?;
        let version =
            Version::parse_for_ecosystem(&wire.version, wire.package.ecosystem()).map_err(serde::de::Error::custom)?;
        let id = Self {
            package: wire.package,
            role: wire.role,
            version,
        };
        id.validate_artifact_slot().map_err(serde::de::Error::custom)?;
        Ok(id)
    }
}

impl ReleaseOperationId {
    pub fn registry_publish(package: ReleasePackageId, version: Version, registry: RegistryBindingId) -> Self {
        Self {
            package,
            role: ReleaseOperationRole::RegistryPublish { registry },
            version,
        }
    }

    pub fn tag(package: ReleasePackageId, version: Version) -> Self {
        Self {
            package,
            role: ReleaseOperationRole::Tag,
            version,
        }
    }

    pub fn forge_release(package: ReleasePackageId, version: Version) -> Self {
        Self {
            package,
            role: ReleaseOperationRole::ForgeRelease,
            version,
        }
    }

    pub fn artifact_upload(slot: ArtifactSlotId) -> Self {
        Self {
            package: slot.package().clone(),
            version: slot.version().clone(),
            role: ReleaseOperationRole::ArtifactUpload { slot },
        }
    }

    pub fn forge_publish(package: ReleasePackageId, version: Version) -> Self {
        Self {
            package,
            role: ReleaseOperationRole::ForgePublish,
            version,
        }
    }

    /// `owner` and `version` are the owning package's, which is what puts the
    /// operation inside the release decision.
    pub fn platform_publish(
        owner: ReleasePackageId,
        version: Version,
        registry: RegistryBindingId,
        platform: PlatformPackageV1,
    ) -> Self {
        Self {
            package: owner,
            role: ReleaseOperationRole::PlatformPublish { registry, platform },
            version,
        }
    }

    fn validate_artifact_slot(&self) -> Result<(), ReleaseOperationError> {
        let Some(slot) = self.role.artifact_slot() else {
            return Ok(());
        };
        if slot.package() != &self.package || slot.version() != &self.version {
            return Err(ReleaseOperationError::MismatchedArtifactSlot);
        }
        Ok(())
    }
}

/// What the operation does to which package version, for messages: `tag of cargo/demo 0.10.0`.
impl std::fmt::Display for ReleaseOperationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let action = match &self.role {
            ReleaseOperationRole::RegistryPublish { registry } => {
                format!("registry publish to {}", registry.registry_key().as_str())
            }
            ReleaseOperationRole::Tag => "tag".to_owned(),
            ReleaseOperationRole::ForgeRelease => "forge release draft".to_owned(),
            ReleaseOperationRole::ArtifactUpload { slot } => {
                format!("artifact upload {} ({})", slot.asset_name(), slot.platform())
            }
            ReleaseOperationRole::ForgePublish => "forge release publication".to_owned(),
            ReleaseOperationRole::PlatformPublish { registry, platform } => format!(
                "platform package publish {} to {}",
                platform.name(),
                registry.registry_key().as_str()
            ),
        };
        write!(f, "{action} of {} {}", self.package, self.version.render())
    }
}

impl PartialOrd for ReleaseOperationId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// Hand-written: `Version` has no `Ord` (SemVer and PEP 440 share no total order). `role` delegates to
// `ReleaseOperationRole`'s derived `Ord`; `version` uses `version_ord_key` because one string such as
// `"1.2.3"` is valid under both grammars, which a `render()`-only key would fold together.
impl Ord for ReleaseOperationId {
    fn cmp(&self, other: &Self) -> Ordering {
        (&self.package, &self.role, version_ord_key(&self.version)).cmp(&(
            &other.package,
            &other.role,
            version_ord_key(&other.version),
        ))
    }
}

/// One canonical DAG node in a durable release intent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseOperation {
    pub(super) id: ReleaseOperationId,
    pub(super) prerequisites: Vec<ReleaseOperationId>,
}

impl ReleaseOperation {
    pub fn registry_publish(
        package: ReleasePackageId,
        version: Version,
        registry: RegistryBindingId,
        prerequisites: Vec<ReleaseOperationId>,
    ) -> Result<Self, ReleaseOperationError> {
        Self::new(
            ReleaseOperationId::registry_publish(package, version, registry),
            prerequisites,
        )
    }

    pub fn tag(
        package: ReleasePackageId,
        version: Version,
        prerequisites: Vec<ReleaseOperationId>,
    ) -> Result<Self, ReleaseOperationError> {
        Self::new(ReleaseOperationId::tag(package, version), prerequisites)
    }

    pub fn forge_release(
        package: ReleasePackageId,
        version: Version,
        prerequisites: Vec<ReleaseOperationId>,
    ) -> Result<Self, ReleaseOperationError> {
        Self::new(ReleaseOperationId::forge_release(package, version), prerequisites)
    }

    pub fn artifact_upload(
        slot: ArtifactSlotId,
        prerequisites: Vec<ReleaseOperationId>,
    ) -> Result<Self, ReleaseOperationError> {
        Self::new(ReleaseOperationId::artifact_upload(slot), prerequisites)
    }

    pub fn forge_publish(
        package: ReleasePackageId,
        version: Version,
        prerequisites: Vec<ReleaseOperationId>,
    ) -> Result<Self, ReleaseOperationError> {
        Self::new(ReleaseOperationId::forge_publish(package, version), prerequisites)
    }

    pub fn new(
        id: ReleaseOperationId,
        mut prerequisites: Vec<ReleaseOperationId>,
    ) -> Result<Self, ReleaseOperationError> {
        id.package
            .check_version(&id.version)
            .map_err(|source| ReleaseOperationError::ForeignVersion {
                package: id.package.clone(),
                source,
            })?;
        id.validate_artifact_slot()?;
        prerequisites.sort();
        if prerequisites.iter().any(|prerequisite| prerequisite == &id) {
            return Err(ReleaseOperationError::SelfPrerequisite { id: Box::new(id) });
        }
        if prerequisites.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(ReleaseOperationError::DuplicatePrerequisite { id: Box::new(id) });
        }
        Ok(Self { id, prerequisites })
    }

    pub fn id(&self) -> &ReleaseOperationId {
        &self.id
    }

    pub fn prerequisites(&self) -> &[ReleaseOperationId] {
        &self.prerequisites
    }
}

/// Errors in exact release-operation construction.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReleaseOperationError {
    #[error("registry key `{raw}` is malformed")]
    MalformedRegistryKey { raw: String },
    #[error("release operation `{id:?}` cannot require itself")]
    SelfPrerequisite { id: Box<ReleaseOperationId> },
    #[error("release operation `{id:?}` has duplicate prerequisites")]
    DuplicatePrerequisite { id: Box<ReleaseOperationId> },
    #[error("artifact upload operation identity must match its slot package and version")]
    MismatchedArtifactSlot,
    #[error("platform package must be an npm name with a safe relative directory")]
    UnsafePlatformPackage,
    #[error("release operation for {package}: {source}")]
    ForeignVersion {
        package: ReleasePackageId,
        source: crate::VersionParseError,
    },
}

/// A registry key from `[registries.<name>]`, `publish-to` or a durable intent. It reaches argv (`cargo publish
/// --registry <key>`), so it stays alphanumeric plus `-`/`_`.
///
/// # Errors
///
/// Returns [`ReleaseOperationError::MalformedRegistryKey`] for an empty,
/// over-long, or out-of-charset key.
pub fn validated_registry_key(raw: String) -> Result<RegistryKey, ReleaseOperationError> {
    // A leading `-` would make `cargo publish --registry <key>` read the key
    // as another option, the same hazard `TagName` already rules out.
    if raw.is_empty()
        || raw.len() > 128
        || raw.starts_with('-')
        || !raw
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(ReleaseOperationError::MalformedRegistryKey { raw });
    }
    Ok(RegistryKey(raw))
}

#[cfg(test)]
mod tests;
