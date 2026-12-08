//! Release fixtures shared by this crate's unit tests.
//!
//! Every state needs a validated run envelope and every state change needs a
//! proof token, so the tests build both here rather than in each module.

use callisto_model::{
    ArtifactDigest, CommitSha, OperationEvent, ProviderEvidenceV1, ProviderObservationV1, ReleaseExecutionStateV1,
    ReleaseIntentV1, ReleaseOperationId, ReleaseOperationRole, ReleaseRunEnvelopeV1, TagName,
};

pub(crate) fn envelope(intent: &ReleaseIntentV1) -> ReleaseRunEnvelopeV1 {
    let orchestration = intent
        .artifact_slots()
        .first()
        .map(|slot| slot.attestation_policy.workflow_commit.clone())
        .unwrap_or_else(|| CommitSha::parse(&"b".repeat(40)).unwrap());
    let manifest = (!intent.artifact_slots().is_empty()).then(|| ArtifactDigest::from_bytes(b"manifest"));
    ReleaseRunEnvelopeV1::new(orchestration, intent, manifest).expect("fixture envelope matches its intent")
}

pub(crate) fn pending_state(intent: &ReleaseIntentV1) -> ReleaseExecutionStateV1 {
    ReleaseExecutionStateV1::new(intent, envelope(intent)).expect("fixture state matches its intent")
}

/// Role-matching evidence, as a real provider adapter would report it.
pub(crate) fn evidence_for(id: &ReleaseOperationId) -> ProviderEvidenceV1 {
    match &id.role {
        ReleaseOperationRole::RegistryPublish { .. } | ReleaseOperationRole::PlatformPublish { .. } => {
            ProviderEvidenceV1::RegistryVersion {
                version: id.version.clone(),
                checksum: None,
                yanked: None,
            }
        }
        ReleaseOperationRole::Tag => ProviderEvidenceV1::GitTag {
            peeled_commit: CommitSha::parse(&"a".repeat(40)).unwrap(),
        },
        ReleaseOperationRole::ForgeRelease | ReleaseOperationRole::ForgePublish => ProviderEvidenceV1::ForgeRelease {
            tag_name: TagName::new_unchecked(format!("v{}", id.version.render())),
            draft: false,
        },
        ReleaseOperationRole::ArtifactUpload { .. } => ProviderEvidenceV1::ArtifactUpload {
            byte_length: 6,
            sha256: ArtifactDigest::from_bytes(b"binary"),
        },
    }
}

pub(crate) fn exact(id: &ReleaseOperationId) -> ProviderObservationV1 {
    ProviderObservationV1::Exact {
        evidence: evidence_for(id),
    }
}

pub(crate) fn attempt_event() -> OperationEvent {
    OperationEvent::Attempt {
        proof: ProviderObservationV1::Absent
            .absent_proof()
            .expect("absent mints a proof"),
    }
}

pub(crate) fn confirmed_event(id: &ReleaseOperationId) -> OperationEvent {
    OperationEvent::Confirmed {
        evidence: exact(id).exact_evidence().expect("exact mints evidence"),
    }
}

pub(crate) fn already_satisfied_event(id: &ReleaseOperationId) -> OperationEvent {
    OperationEvent::ObservedExactBeforeEffect {
        evidence: exact(id).exact_evidence().expect("exact mints evidence"),
    }
}

/// Drives one operation through the only legal path to `Published`.
pub(crate) fn publish_operation(state: &mut ReleaseExecutionStateV1, id: &ReleaseOperationId) {
    state.apply(id, &attempt_event()).unwrap();
    state.apply(id, &confirmed_event(id)).unwrap();
}

/// A way a verified regular artifact can be swapped before its upload.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum ArtifactSwap {
    ChangedBytes,
    SymlinkToSameBytes,
    FifoServingSameBytes,
    Removed,
}

#[cfg(unix)]
impl ArtifactSwap {
    pub(crate) const ALL: [Self; 4] = [
        Self::ChangedBytes,
        Self::SymlinkToSameBytes,
        Self::FifoServingSameBytes,
        Self::Removed,
    ];

    /// Swaps the file at `path`, which held `original`. Keep the guard alive until the upload is attempted.
    pub(crate) fn apply(self, path: &std::path::Path, original: &'static [u8]) -> SwapGuard {
        std::fs::remove_file(path).unwrap();
        match self {
            Self::ChangedBytes => std::fs::write(path, b"changed after verification").unwrap(),
            Self::SymlinkToSameBytes => {
                let target = path.with_file_name("swap-target");
                std::fs::write(&target, original).unwrap();
                std::os::unix::fs::symlink(target, path).unwrap();
            }
            Self::FifoServingSameBytes => {
                assert!(std::process::Command::new("mkfifo")
                    .arg(path)
                    .status()
                    .unwrap()
                    .success());
                let fifo = path.to_path_buf();
                let writer = std::thread::spawn(move || {
                    use std::io::Write;
                    let mut file = std::fs::OpenOptions::new().write(true).open(fifo).unwrap();
                    file.write_all(original).unwrap();
                });
                return SwapGuard(Some((path.to_path_buf(), writer)));
            }
            Self::Removed => {}
        }
        SwapGuard(None)
    }

    pub(crate) fn is_refusal(self, error: &crate::GraphError) -> bool {
        match self {
            Self::Removed => matches!(error, crate::GraphError::ArtifactRead { .. }),
            Self::ChangedBytes => matches!(error, crate::GraphError::ArtifactBytesMismatch { .. }),
            Self::SymlinkToSameBytes | Self::FifoServingSameBytes => {
                matches!(error, crate::GraphError::UnsafeArtifactPath { .. })
            }
        }
    }
}

/// Releases a FIFO writer the checker refused to read from.
#[cfg(unix)]
pub(crate) struct SwapGuard(Option<(std::path::PathBuf, std::thread::JoinHandle<()>)>);

#[cfg(unix)]
impl Drop for SwapGuard {
    fn drop(&mut self) {
        if let Some((fifo, writer)) = self.0.take() {
            let _reader = std::fs::OpenOptions::new().read(true).write(true).open(fifo).unwrap();
            writer.join().unwrap();
        }
    }
}
