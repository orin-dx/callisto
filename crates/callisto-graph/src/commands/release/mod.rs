//! Fresh, graph-owned authorization for durable release intents.
//!
//! This module intentionally takes a root, locator, and runner rather than a
//! `Workspace`. A workspace caches parsed manifests and config for a normal
//! command invocation; accepting one here would make an already observed
//! graph look current after the filesystem changed.
//!
//! The split is by responsibility: `derive` turns a decision into an
//! immutable intent, `binding` canonicalizes every destination, `provider`
//! is the port through which all remote facts and effects flow, and
//! `capability` is the validated authorization the executor holds.

/// Reason carried by [`crate::GraphError::ReleaseIntentStale`] (E124); real reasons are constructible only from this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaleReason {
    kind: StaleKind,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
enum StaleKind {
    #[error("the re-observed Git commit trust evidence no longer matches what the intent was validated against")]
    TrustEvidenceChanged,
    #[error("the re-observed source identity no longer matches what the intent was validated against")]
    SourceIdentityChanged,
    #[error("the re-observed Git push remote no longer matches what the intent was validated against")]
    GitRemoteChanged,
    #[error("a fresh derivation from the current workspace no longer matches the intent that was validated")]
    IntentDiffersFromFreshDerivation,
}

impl std::fmt::Display for StaleReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.kind, formatter)
    }
}

impl StaleReason {
    fn trust_evidence_changed() -> Self {
        StaleReason {
            kind: StaleKind::TrustEvidenceChanged,
        }
    }

    fn source_identity_changed() -> Self {
        StaleReason {
            kind: StaleKind::SourceIdentityChanged,
        }
    }

    fn git_remote_changed() -> Self {
        StaleReason {
            kind: StaleKind::GitRemoteChanged,
        }
    }

    fn intent_differs_from_fresh_derivation() -> Self {
        StaleReason {
            kind: StaleKind::IntentDiffersFromFreshDerivation,
        }
    }
}

mod binding;
mod capability;
mod derive;
mod github;
mod local;
mod notes;
mod pending;
pub(crate) mod provider;
mod version_commit;

use super::release_artifacts;

pub(crate) use binding::Origin;
pub(crate) use capability::canonical_root;
pub use capability::{
    build_release_intent, validate_local_release_intent, validate_release_intent, UncheckedName, ValidatedReleaseIntent,
};
#[cfg(test)]
pub(crate) use derive::canonical_operation_order;
pub(crate) use derive::is_platform_package;
pub use derive::ArtifactBuildPolicy;
pub(crate) use derive::GitRemoteRequirement;
pub use local::{
    ci_release_route, origin_tag_probe, plan_loaded_release, plan_workspace_release, plan_workspace_release_offline,
    CiReleaseRoute, LocalReleasePlan, LocalReleaseSource, OriginTagProbe,
};
pub use pending::pending_releases;
pub(crate) use provider::policy::{programs, timeouts};
pub use provider::{ReleasePreflight, ReleaseProviderSet};

#[cfg(test)]
pub(crate) mod tests;
