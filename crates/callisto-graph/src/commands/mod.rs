use callisto_model::{Diagnostic, DiagnosticSeverity};

pub(crate) mod git_batch;
pub mod init;
pub mod matrix;
pub mod pr_body;
pub mod registry_argv;
pub mod release;
pub mod release_artifacts;
pub mod release_decision;
pub mod release_execution;
#[cfg(test)]
mod release_simulator;
#[cfg(test)]
pub(crate) mod release_test_support;
pub mod snapshot;
pub mod status;
pub mod version;

pub use callisto_model::{ReleaseDecisionEntry, ReleaseDecisionError, ReleaseDecisionV1, ReleaseInclusionReason};
pub use matrix::{matrix, MatrixOptions};
pub use pr_body::{compose_pr_body, render_pr_body_from_preview, PrBodyOptions};
pub use release::{
    build_release_intent, ci_release_route, origin_tag_probe, pending_releases, plan_loaded_release,
    plan_workspace_release, plan_workspace_release_offline, validate_local_release_intent, validate_release_intent,
    ArtifactBuildPolicy, CiReleaseRoute, LocalReleasePlan, LocalReleaseSource, OriginTagProbe, ReleasePreflight,
    ReleaseProviderSet, UncheckedName, ValidatedReleaseIntent,
};
pub use release_artifacts::{
    artifact_manifest_entries, require_sealed_publishes, seal_npm_tarballs, seal_python_distributions,
    verify_artifact_manifest, VerifiedArtifactManifest,
};
pub use release_decision::{
    derive_release_commit_decision, derive_release_decision, derive_selected_release_decision, pending_version_work,
};
pub use release_execution::execute_release;
pub use snapshot::{plan_snapshot, validate_tag};
pub use status::{status, StatusOptions};
pub use version::{
    check_partial_run, plan_version, plan_version_dated, resume_identity_changes, resume_input_changes, VersionOptions,
};

pub fn escalate(diagnostics: &mut [Diagnostic], strict: bool) {
    for d in diagnostics {
        if strict && d.escalated_by == Some(callisto_model::StrictFlag::Strict) {
            d.severity = DiagnosticSeverity::Error;
        }
    }
}
