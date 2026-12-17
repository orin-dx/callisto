use std::collections::BTreeSet;

use michi_graph::{Dag, Order, Violation};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    ArtifactSlotId, CanonicalTranscript, IntentDigest, ReleaseDecisionV1, ReleaseInputSnapshotError,
    ReleaseInputSnapshotV1, ReleaseInputSnapshotV1Wire, ReleaseOperation, ReleaseOperationId, ReleaseOperationRole,
};

/// An immutable, canonical authorization intent. Graph owns its construction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "ReleaseIntentV1Wire", rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseIntentV1 {
    schema_version: u8,
    decision: ReleaseDecisionV1,
    snapshot: ReleaseInputSnapshotV1,
    operations: Vec<ReleaseOperation>,
    artifact_slots: Vec<ArtifactSlotId>,
    digest: IntentDigest,
}

/// The on-the-wire shape of [`ReleaseIntentV1`], before its invariants are checked.
///
/// Deserializing this (rather than `ReleaseIntentV1` itself) then calling
/// [`ReleaseIntentV1::from_wire`] keeps a caller's own typed [`ReleaseIntentError`]
/// intact -- deserializing straight into `ReleaseIntentV1` still validates, but folds a
/// validation failure into a generic `serde` string error, losing the code.
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseIntentV1Wire {
    schema_version: u8,
    decision: ReleaseDecisionV1,
    snapshot: ReleaseInputSnapshotV1Wire,
    operations: Vec<ReleaseOperation>,
    artifact_slots: Vec<ArtifactSlotId>,
    digest: IntentDigest,
}

impl ReleaseIntentV1 {
    /// Validates an already-parsed wire value into a well-formed intent.
    pub fn from_wire(wire: ReleaseIntentV1Wire) -> Result<Self, ReleaseIntentError> {
        if wire.schema_version != Self::SCHEMA_VERSION {
            return Err(ReleaseIntentError::UnsupportedSchemaVersion {
                type_name: "release intent",
                found: wire.schema_version,
                expected: Self::SCHEMA_VERSION,
            });
        }
        let snapshot = ReleaseInputSnapshotV1::try_from(wire.snapshot).map_err(|error| match error {
            ReleaseInputSnapshotError::UnsupportedSchemaVersion { found } => {
                ReleaseIntentError::UnsupportedSchemaVersion {
                    type_name: "release intent snapshot",
                    found,
                    expected: ReleaseInputSnapshotV1::SCHEMA_VERSION,
                }
            }
            ReleaseInputSnapshotError::NotCanonical | ReleaseInputSnapshotError::DuplicatePackage => {
                ReleaseIntentError::PackagesNotCanonical
            }
        })?;
        let intent = Self::new(wire.decision, snapshot, wire.operations, wire.artifact_slots)?;
        if intent.digest != wire.digest {
            return Err(ReleaseIntentError::DigestMismatch);
        }
        Ok(intent)
    }
}

impl TryFrom<ReleaseIntentV1Wire> for ReleaseIntentV1 {
    type Error = ReleaseIntentError;

    fn try_from(wire: ReleaseIntentV1Wire) -> Result<Self, Self::Error> {
        Self::from_wire(wire)
    }
}

impl ReleaseIntentV1 {
    /// 3 adds the `forgePublish` role: publication is its own operation after
    /// every artifact upload, so a version-2 intent's DAG is not executable here.
    /// 4 adds the `platformPublish` role, which an earlier reader cannot execute.
    /// 5 removes the release `profile`.
    /// 6 spells the crates.io registry key `crates-io`.
    /// 7 removes the `trustProfile`.
    pub const SCHEMA_VERSION: u8 = 7;

    pub fn new(
        decision: ReleaseDecisionV1,
        snapshot: ReleaseInputSnapshotV1,
        operations: Vec<ReleaseOperation>,
        mut artifact_slots: Vec<ArtifactSlotId>,
    ) -> Result<Self, ReleaseIntentError> {
        validate_operations(&operations)?;
        validate_operation_roster(&decision, &operations)?;
        artifact_slots.sort();
        if artifact_slots.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(ReleaseIntentError::DuplicateArtifactSlot);
        }
        if let Some(slot) = artifact_slots.iter().find(|slot| {
            !decision
                .entries()
                .iter()
                .any(|entry| &entry.package == slot.package() && &entry.target_version == slot.version())
        }) {
            return Err(ReleaseIntentError::ArtifactSlotOutsideDecision {
                package: slot.package().to_string(),
                version: slot.version().to_string(),
                asset: slot.asset_name().to_owned(),
            });
        }
        validate_artifact_upload_roster(&operations, &artifact_slots)?;
        let digest = digest_intent(&decision, &snapshot, &operations, &artifact_slots);
        Ok(Self {
            schema_version: Self::SCHEMA_VERSION,
            decision,
            snapshot,
            operations,
            artifact_slots,
            digest,
        })
    }

    pub fn schema_version(&self) -> u8 {
        self.schema_version
    }

    pub fn decision(&self) -> &ReleaseDecisionV1 {
        &self.decision
    }

    pub fn snapshot(&self) -> &ReleaseInputSnapshotV1 {
        &self.snapshot
    }

    /// The operations in canonical order.
    pub fn operations(&self) -> &[ReleaseOperation] {
        &self.operations
    }

    /// The artifact slots, sorted.
    pub fn artifact_slots(&self) -> &[ArtifactSlotId] {
        &self.artifact_slots
    }

    pub fn digest(&self) -> &IntentDigest {
        &self.digest
    }
}

fn digest_intent(
    decision: &ReleaseDecisionV1,
    snapshot: &ReleaseInputSnapshotV1,
    operations: &[ReleaseOperation],
    artifact_slots: &[ArtifactSlotId],
) -> IntentDigest {
    let mut transcript = CanonicalTranscript::intent_v1();
    transcript.push_bytes("schema", [ReleaseIntentV1::SCHEMA_VERSION]);
    transcript.push_str("decision", decision.digest().as_str());
    transcript.push_str("snapshot", snapshot.digest().as_str());
    for operation in operations {
        transcript.push_str("operation", &operation_id_text(&operation.id));
        for prerequisite in &operation.prerequisites {
            transcript.push_str("prerequisite", &operation_id_text(prerequisite));
        }
    }
    for slot in artifact_slots {
        transcript.push_str("artifact-slot.package", &slot.package().to_string());
        transcript.push_str("artifact-slot.version", slot.version().render());
        transcript.push_str("artifact-slot.platform", slot.platform());
        transcript.push_str("artifact-slot.asset", slot.asset_name());
        transcript.push_str(
            "artifact-slot.repository",
            &slot.attestation_policy.repository.as_slug(),
        );
        transcript.push_str("artifact-slot.workflow-path", slot.attestation_policy.workflow_path());
        transcript.push_str(
            "artifact-slot.workflow-commit",
            slot.attestation_policy.workflow_commit.as_str(),
        );
    }
    IntentDigest::from_transcript(&transcript)
}

fn validate_operation_roster(
    decision: &ReleaseDecisionV1,
    operations: &[ReleaseOperation],
) -> Result<(), ReleaseIntentError> {
    let roster = decision.entries();
    for operation in operations {
        if !roster
            .iter()
            .any(|entry| entry.package == operation.id.package && entry.target_version == operation.id.version)
        {
            return Err(ReleaseIntentError::OperationOutsideDecision {
                id: Box::new(operation.id.clone()),
            });
        }
    }
    Ok(())
}

fn validate_artifact_upload_roster(
    operations: &[ReleaseOperation],
    artifact_slots: &[ArtifactSlotId],
) -> Result<(), ReleaseIntentError> {
    let mut uploads = operations
        .iter()
        .filter_map(|operation| operation.id.role.artifact_slot())
        .collect::<Vec<_>>();
    uploads.sort();
    if uploads.iter().copied().ne(artifact_slots.iter()) {
        return Err(ReleaseIntentError::MismatchedArtifactUploadRoster);
    }
    Ok(())
}

pub(super) fn operation_id_text(id: &ReleaseOperationId) -> String {
    let role = match &id.role {
        ReleaseOperationRole::RegistryPublish { registry } => format!(
            "publish:{}:{}",
            registry.registry_key().as_str(),
            registry.binding_digest().as_str()
        ),
        ReleaseOperationRole::Tag => "tag".to_string(),
        ReleaseOperationRole::ForgeRelease => "forge-release".to_string(),
        ReleaseOperationRole::ArtifactUpload { slot } => format!(
            "artifact-upload:{}:{}:{}:{}:{}:{}",
            slot.platform(),
            slot.asset_name(),
            slot.attestation_policy.repository,
            slot.attestation_policy.workflow_path(),
            slot.attestation_policy.workflow_commit.as_str(),
            slot.version().render(),
        ),
        ReleaseOperationRole::ForgePublish => "forge-publish".to_string(),
        ReleaseOperationRole::PlatformPublish { registry, platform } => format!(
            "platform-publish:{}:{}:{}:{}",
            registry.registry_key().as_str(),
            registry.binding_digest().as_str(),
            platform.name(),
            platform.directory(),
        ),
    };
    format!("{}|{}|{}", id.package, role, id.version.render())
}

fn validate_operations(operations: &[ReleaseOperation]) -> Result<(), ReleaseIntentError> {
    let mut ids = BTreeSet::new();
    for operation in operations {
        if !ids.insert(operation.id.clone()) {
            return Err(ReleaseIntentError::DuplicateOperation {
                id: Box::new(operation.id.clone()),
            });
        }
    }
    for operation in operations {
        if operation.prerequisites.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(ReleaseIntentError::NonCanonicalPrerequisiteOrder {
                id: Box::new(operation.id.clone()),
            });
        }
        for prerequisite in &operation.prerequisites {
            if prerequisite == &operation.id {
                return Err(ReleaseIntentError::SelfPrerequisite {
                    id: Box::new(operation.id.clone()),
                });
            }
            if !ids.contains(prerequisite) {
                return Err(ReleaseIntentError::UnknownPrerequisite {
                    id: Box::new(operation.id.clone()),
                    prerequisite: Box::new(prerequisite.clone()),
                });
            }
        }
    }
    let canonical = canonical_operation_order(
        operations
            .iter()
            .map(|operation| (operation.id.clone(), operation.prerequisites.clone())),
    )?;
    if operations.iter().map(ReleaseOperation::id).ne(canonical.iter()) {
        return Err(ReleaseIntentError::NonCanonicalOperationOrder);
    }
    Ok(())
}

/// The canonical order of release operations: the smallest topological order by operation id, so the same operations
/// always order the same way. Each operation comes with its prerequisites.
///
/// # Errors
///
/// The first problem found, in this order: a repeated operation, a prerequisite that is no operation, an operation
/// that is its own prerequisite, then a cycle, named by one operation on it.
pub fn canonical_operation_order(
    operations: impl IntoIterator<Item = (ReleaseOperationId, Vec<ReleaseOperationId>)>,
) -> Result<Vec<ReleaseOperationId>, ReleaseIntentError> {
    let dag = Dag::from_nodes(operations, Order::Key).map_err(|violations| {
        let first = violations.into_iter().find_map(|violation| match violation {
            Violation::DuplicateNode { key } => Some(ReleaseIntentError::DuplicateOperation { id: Box::new(key) }),
            Violation::UnknownDependency {
                dependent,
                prerequisite,
            } => Some(ReleaseIntentError::UnknownPrerequisite {
                id: Box::new(dependent),
                prerequisite: Box::new(prerequisite),
            }),
            Violation::SelfDependency { key } => Some(ReleaseIntentError::SelfPrerequisite { id: Box::new(key) }),
            Violation::Cycle(cycle) => cycle.members().first().map(|id| ReleaseIntentError::Cycle {
                id: Box::new(id.clone()),
            }),
            _ => None,
        });
        // Only a graph too large to hold in memory reports nothing above.
        first.unwrap_or(ReleaseIntentError::NonCanonicalOperationOrder)
    })?;
    Ok(dag.keys_in_order().cloned().collect())
}

/// Validation failure for a durable intent DAG.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, miette::Diagnostic)]
pub enum ReleaseIntentError {
    #[error("release operation `{id:?}` is not authorized by the embedded release decision")]
    #[diagnostic(
        code(E285),
        help("only include operations for packages present in the release decision")
    )]
    OperationOutsideDecision { id: Box<ReleaseOperationId> },
    #[error("release intent repeats an artifact slot")]
    #[diagnostic(code(E286), help("list each artifact slot at most once"))]
    DuplicateArtifactSlot,
    #[error(
        "asset `{asset}` is built by `{package}@{version}`, which is not in this release; \
         release it too, or put it in the product's [[fixed-group]]"
    )]
    #[diagnostic(
        code(E287),
        help("release the asset's package too, or put it in the product's [[fixed-group]]")
    )]
    ArtifactSlotOutsideDecision {
        package: String,
        version: String,
        asset: String,
    },
    #[error("artifact upload operations must exactly match the declared artifact slots")]
    #[diagnostic(
        code(E288),
        help("make each artifact slot correspond to exactly one artifact upload operation")
    )]
    MismatchedArtifactUploadRoster,
    #[error("release operations are not in canonical order")]
    #[diagnostic(code(E289), help("re-derive the intent instead of hand-editing operation order"))]
    NonCanonicalOperationOrder,
    #[error("duplicate release operation `{id:?}`")]
    #[diagnostic(code(E290), help("list each release operation at most once"))]
    DuplicateOperation { id: Box<ReleaseOperationId> },
    #[error("prerequisites for `{id:?}` are not in canonical order")]
    #[diagnostic(code(E291), help("re-derive the intent instead of hand-editing prerequisite order"))]
    NonCanonicalPrerequisiteOrder { id: Box<ReleaseOperationId> },
    #[error("release operation `{id:?}` requires unknown operation `{prerequisite:?}`")]
    #[diagnostic(
        code(E292),
        help("only reference prerequisites that are also in the intent's operation list")
    )]
    UnknownPrerequisite {
        id: Box<ReleaseOperationId>,
        prerequisite: Box<ReleaseOperationId>,
    },
    #[error("release operation `{id:?}` requires itself")]
    #[diagnostic(code(E293), help("remove the operation from its own prerequisite list"))]
    SelfPrerequisite { id: Box<ReleaseOperationId> },
    #[error("release operation DAG contains a cycle at `{id:?}`")]
    #[diagnostic(code(E294), help("break the prerequisite cycle among release operations"))]
    Cycle { id: Box<ReleaseOperationId> },
    #[error("unsupported {type_name} schema version {found}; this build reads version {expected}")]
    #[diagnostic(
        code(E295),
        help(
            "re-run `callisto release plan` with this build to write the intent again; a build reads only the release files it writes"
        )
    )]
    UnsupportedSchemaVersion {
        type_name: &'static str,
        found: u8,
        expected: u8,
    },
    #[error("release input packages are not canonical")]
    #[diagnostic(code(E296), help("re-derive the intent instead of hand-editing package order"))]
    PackagesNotCanonical,
    #[error("release intent digest does not match canonical content")]
    #[diagnostic(code(E297), help("re-derive the intent instead of hand-editing its fields"))]
    DigestMismatch,
}

#[cfg(test)]
mod tests;
