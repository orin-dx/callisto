//! The release executor.
//!
//! Every run starts from a fresh in-memory state and observes each provider
//! before acting, so a rerun adopts whatever an earlier run already landed.

use std::collections::BTreeSet;

use michi_graph::{Dag, Order};

use callisto_model::{
    ApplyPermit, OperationEvent, OperationState, ReleaseExecutionStateV1, ReleaseIntentV1, ReleaseOperationId,
    ReleaseOperationRole, ReleaseRunEnvelopeV1, ReleaseStateError,
};

use crate::GraphError;

use super::release::{ReleasePreflight, ReleaseProviderSet};
use super::release_artifacts::VerifiedArtifactManifest;
use crate::error::ReleasePreconditionRequirement;

/// What the executor just did with one operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationStep {
    /// The exact effect was already there, so nothing was issued.
    Adopted,
    /// A registry publish was issued and the registry has not shown it yet; `Done` follows if it does.
    Sent,
    /// This run issued the effect and saw it land.
    Done,
}

/// Executes eligible operations one at a time.
///
/// The run `envelope` was created and validated before this call. Each
/// operation is observed once before any effect: an exact observation is
/// adopted as already satisfied, an absent one is published and confirmed,
/// and anything else stops the run before an effect is issued. `progress` hears of
/// each step as it happens, including those of a run that later fails.
pub fn execute_release<P: ReleaseProviderSet + ?Sized>(
    capability: &P,
    permit: &ApplyPermit,
    envelope: &ReleaseRunEnvelopeV1,
    artifacts: Option<&VerifiedArtifactManifest<'_>>,
    progress: &mut dyn FnMut(&ReleaseOperationId, OperationStep),
) -> Result<ReleaseExecutionStateV1, GraphError> {
    let intent = capability.intent();
    require_verified_artifact_manifest(intent, artifacts)?;
    envelope
        .validate_for_intent(intent)
        .map_err(|source| GraphError::ReleaseRunEnvelope { source })?;
    let mut state = ReleaseExecutionStateV1::new(intent, envelope.clone())
        .map_err(|source| GraphError::ReleaseExecutionState { source })?;
    let dag = operation_dag(intent)?;
    // Registry publishes issued but not yet seen on their registry; they stay `Attempting` until they are.
    let mut issued = BTreeSet::new();
    let mut wave: Option<ConfirmationWave> = None;
    loop {
        let Some(operation) = eligible_in(&dag, &state, &issued).first().cloned() else {
            let Some(open) = wave.as_mut() else {
                break;
            };
            settle_issued(capability, artifacts, &mut state, &mut issued, open, progress)?;
            if issued.is_empty() {
                wave = None;
            }
            continue;
        };
        capability.recheck_trust()?;
        match capability.preflight(&operation, artifacts)? {
            ReleasePreflight::AlreadySatisfied { evidence } => {
                apply(
                    &mut state,
                    &operation,
                    &OperationEvent::ObservedExactBeforeEffect { evidence },
                )?;
                progress(&operation, OperationStep::Adopted);
            }
            ReleasePreflight::Proceed { proof } => {
                let attempt = OperationEvent::Attempt { proof };
                apply(&mut state, &operation, &attempt)?;
                // The proof stays borrowed from the recorded attempt: only an
                // attempt may authorize the effect that follows it.
                let OperationEvent::Attempt { proof } = &attempt else {
                    return Err(GraphError::ReleaseInvariant {
                        detail: "the attempt event just built is not an Attempt".to_owned(),
                    });
                };
                if capability.defers_confirmation(&operation) {
                    capability.issue(permit, proof, &operation, artifacts)?;
                    let issued_at = capability.now();
                    wave.get_or_insert_with(|| ConfirmationWave::open(issued_at))
                        .extend_to(issued_at + capability.confirmation_window(&operation));
                    progress(&operation, OperationStep::Sent);
                    issued.insert(operation);
                } else {
                    let evidence = capability.publish(permit, proof, &operation, artifacts)?;
                    apply(&mut state, &operation, &OperationEvent::Confirmed { evidence })?;
                    progress(&operation, OperationStep::Done);
                }
            }
        }
    }
    require_terminal_success(intent, &state)?;
    Ok(state)
}

/// The single seam through which this executor changes state.
fn apply(
    state: &mut ReleaseExecutionStateV1,
    operation: &ReleaseOperationId,
    event: &OperationEvent,
) -> Result<(), GraphError> {
    state
        .apply(operation, event)
        .map(|_| ())
        .map_err(|source| match source {
            ReleaseStateError::EvidenceRejected(source) => GraphError::ReleaseProviderObservation { source },
            source => GraphError::ReleaseExecutionState { source },
        })
}

/// Refuses to report success until every operation has an observed terminal
/// success state.
fn require_terminal_success(intent: &ReleaseIntentV1, state: &ReleaseExecutionStateV1) -> Result<(), GraphError> {
    let count = intent
        .operations()
        .iter()
        .filter(|operation| {
            !state
                .operation_state(operation.id())
                .is_some_and(OperationState::is_success)
        })
        .count();
    if count == 0 {
        Ok(())
    } else {
        Err(GraphError::ReleaseIncomplete { count })
    }
}

/// Requires the verification capability whenever `intent` declares compiled
/// binary slots. Its private constructor already proved both manifest binding
/// and local byte/attestation identity.
fn require_verified_artifact_manifest(
    intent: &ReleaseIntentV1,
    artifacts: Option<&VerifiedArtifactManifest<'_>>,
) -> Result<(), GraphError> {
    match (intent.artifact_slots().is_empty(), artifacts) {
        (true, None) => Ok(()),
        (true, Some(artifacts)) if callisto_model::has_sealable_publishes(intent) => {
            require_artifact_manifest_matches_intent(intent, Some(artifacts.manifest()))
        }
        (true, Some(_)) => Err(GraphError::ReleaseInvariant {
            detail: "verified artifact manifest supplied for a release intent with nothing to seal".to_owned(),
        }),
        (false, Some(artifacts)) => require_artifact_manifest_matches_intent(intent, Some(artifacts.manifest())),
        (false, None) => Err(GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::VerifiedArtifactManifest,
        }),
    }
}

/// Validates the serializable manifest independently of local byte and
/// attestation verification. Kept as a focused invariant helper for tests;
/// production execution requires `VerifiedArtifactManifest` above.
fn require_artifact_manifest_matches_intent(
    intent: &ReleaseIntentV1,
    artifacts: Option<&callisto_model::ArtifactManifestV1>,
) -> Result<(), GraphError> {
    match (intent.artifact_slots().is_empty(), artifacts) {
        (true, None) => Ok(()),
        (true, Some(manifest)) | (false, Some(manifest)) => manifest
            .validate_for_intent(intent)
            .map_err(|source| GraphError::ArtifactManifest { source }),
        (false, None) => Err(GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::ArtifactManifestProvided,
        }),
    }
}

/// The intent's operations as a DAG, built once per run. A constructed intent is already a proven DAG, so a failure
/// here means the intent was altered after validation.
pub(crate) fn operation_dag(intent: &ReleaseIntentV1) -> Result<Dag<ReleaseOperationId>, GraphError> {
    Dag::from_nodes(
        intent
            .operations()
            .iter()
            .map(|operation| (operation.id().clone(), operation.prerequisites().to_vec())),
        Order::Key,
    )
    .map_err(|violations| GraphError::ReleaseInvariant {
        detail: format!("the release operations do not form a valid DAG: {violations}"),
    })
}

/// The wait for issued publishes to show. It opens when the first of them is issued and stays open until none is
/// outstanding, so a publish confirmed along the way does not start the window again, and it runs on the clock, so the
/// time spent looking counts. Each publish gets its own window from the moment it was issued, so the wave ends when
/// the last one's window does, not the first one's. The looks keep their schedule from one settle to the next.
struct ConfirmationWave {
    deadline: std::time::Instant,
    looks: u32,
}

impl ConfirmationWave {
    fn open(now: std::time::Instant) -> Self {
        ConfirmationWave {
            deadline: now,
            looks: 0,
        }
    }

    fn extend_to(&mut self, deadline: std::time::Instant) {
        self.deadline = self.deadline.max(deadline);
    }
}

/// Looks at every issued operation until one is shown, so the run goes on with whatever that unlocks, or gives up
/// once the registries have had their whole window.
///
/// Each look is one observation per issued operation, and the issued operations are looked at together: the wait is
/// the slowest registry's, not the sum of them.
fn settle_issued<P: ReleaseProviderSet + ?Sized>(
    capability: &P,
    artifacts: Option<&VerifiedArtifactManifest<'_>>,
    state: &mut ReleaseExecutionStateV1,
    issued: &mut BTreeSet<ReleaseOperationId>,
    wave: &mut ConfirmationWave,
    progress: &mut dyn FnMut(&ReleaseOperationId, OperationStep),
) -> Result<(), GraphError> {
    let window = issued
        .iter()
        .map(|id| capability.confirmation_window(id))
        .max()
        .unwrap_or_default();
    loop {
        let mut progressed = false;
        for id in issued.clone() {
            // A look waits no longer than the window has left, so a registry that asks for long waits cannot hold it
            // past, and the looks of one pass share what is left.
            let patience = wave.deadline.saturating_duration_since(capability.now());
            if let Some(evidence) = capability.settle(&id, artifacts, patience)? {
                apply(state, &id, &OperationEvent::Confirmed { evidence })?;
                progress(&id, OperationStep::Done);
                issued.remove(&id);
                progressed = true;
            }
        }
        if issued.is_empty() || progressed {
            return Ok(());
        }
        let remaining = wave.deadline.saturating_duration_since(capability.now());
        if remaining.is_zero() {
            let mut unconfirmed = issued.iter();
            let Some(first) = unconfirmed.next() else {
                return Ok(());
            };
            for other in unconfirmed {
                crate::note::advise(
                    &mut std::io::stderr(),
                    format_args!("warning: {other} is also still not shown by its registry\n"),
                );
            }
            return Err(GraphError::RegistryPublishUnconfirmed {
                package: first.package.name().to_owned(),
                version: first.version.clone(),
                waited: window,
            });
        }
        let wait = crate::commands::release::provider::policy::visibility_backoff(wave.looks).min(remaining);
        capability.pause(wait);
        wave.looks = wave.looks.saturating_add(1);
    }
}

/// A registry publish, which is issued now and shown later.
fn is_registry_effect(id: &ReleaseOperationId) -> bool {
    matches!(
        id.role,
        ReleaseOperationRole::RegistryPublish { .. } | ReleaseOperationRole::PlatformPublish { .. }
    )
}

/// The pending operations that may start, in the intent's canonical order.
///
/// An operation may start when every one of its transitive prerequisites is `Published` or `AlreadySatisfied`. A
/// registry publish may also follow a registry publish that is only `issued`: npm takes a package whose dependency is
/// not visible yet, and everything announced (tag, release, uploads, publication) still waits for the version to be
/// shown. `ready` checks direct prerequisites; the ancestor check keeps a defective executor that recorded a later
/// operation's success before its prerequisite from making anything behind it eligible.
pub(crate) fn eligible_in(
    dag: &Dag<ReleaseOperationId>,
    state: &ReleaseExecutionStateV1,
    issued: &BTreeSet<ReleaseOperationId>,
) -> Vec<ReleaseOperationId> {
    let succeeded = |id: &ReleaseOperationId| state.operation_state(id).is_some_and(OperationState::is_success);
    dag.ready(
        |id| succeeded(id) || issued.contains(id),
        |id| state.operation_state(id) == Some(OperationState::Pending),
    )
    .filter_map(|ix| dag.key(ix).map(|id| (ix, id)))
    .filter(|(ix, id)| {
        dag.ancestors(&[*ix]).into_iter().all(|ancestor| {
            dag.key(ancestor).is_some_and(|prerequisite| {
                succeeded(prerequisite)
                    || (issued.contains(prerequisite) && is_registry_effect(id) && is_registry_effect(prerequisite))
            })
        })
    })
    .map(|(_, id)| id.clone())
    .collect()
}

/// [`eligible_in`] for a caller that has only the intent and issued nothing.
#[cfg(test)]
pub(crate) fn eligible_operations(
    intent: &ReleaseIntentV1,
    state: &ReleaseExecutionStateV1,
) -> Vec<ReleaseOperationId> {
    let dag = operation_dag(intent).expect("a test intent is a valid DAG");
    eligible_in(&dag, state, &BTreeSet::new())
}

#[cfg(test)]
mod tests;
