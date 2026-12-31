//! The registry-publish role: one adapter per ecosystem, selected once.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use callisto_model::{
    normalize_pypi_project_name, CommandOutput, Ecosystem, ExactEvidence, ProviderConflictReason, ProviderEvidenceV1,
    ProviderIndeterminateCause, ProviderObservationV1, PublishOutcome, RegistryError, RegistryKey, ReleaseOperationId,
    Version,
};

use crate::commands::registry_argv;
use crate::error::{CommandFailure, RemoteConflict};
use crate::GraphError;

use super::http::parse_http_response;
use super::policy::{self, programs, run_observation, timeouts, Attempt};
use super::pypi_files::{self, BuiltFile, BuiltSet, PypiSimpleFile, PypiSimpleIndex};
use super::repository;
use super::{
    preflight_from_observation, wrong_role, EffectAuthorization, PreparedOperation, ProviderContext, ProviderRequest,
    PublishRoute, RegistryPublishOperation, ReleasePreflight, ReleaseProvider, VerifiedArtifactManifest,
};
use crate::commands::release_artifacts::check_artifact_bytes;

pub(crate) struct RegistryProvider;

impl ReleaseProvider for RegistryProvider {
    fn observe(
        &self,
        context: &ProviderContext<'_>,
        request: &ProviderRequest<'_>,
    ) -> Result<ProviderObservationV1, GraphError> {
        let operation = registry_operation(request)?;
        registry_observation(adapter_for(request.id.package.ecosystem()), context, operation)
    }

    fn preflight_conflict(&self) -> RemoteConflict {
        RemoteConflict::RegistryVersionDiffers
    }

    fn preflight(
        &self,
        context: &ProviderContext<'_>,
        request: &ProviderRequest<'_>,
    ) -> Result<ReleasePreflight, GraphError> {
        let adapter = adapter_for(request.id.package.ecosystem());
        let operation = registry_operation(request)?;
        let preflight = adapter.preflight(context, request.id, operation, request.artifacts)?;
        if matches!(preflight, ReleasePreflight::AlreadySatisfied { .. }) {
            warn_if_foreign_repository(adapter, context, request.id, operation);
            warn_if_different_bytes(adapter, context, request.id, operation, request.artifacts);
        }
        Ok(preflight)
    }

    fn defers_confirmation(&self, request: &ProviderRequest<'_>) -> bool {
        adapter_for(request.id.package.ecosystem()).defers_confirmation()
    }

    fn issue(
        &self,
        context: &ProviderContext<'_>,
        request: &ProviderRequest<'_>,
        _effect: &EffectAuthorization<'_>,
    ) -> Result<(), GraphError> {
        let operation = registry_operation(request)?;
        let adapter = adapter_for(request.id.package.ecosystem());
        if !adapter.defers_confirmation() {
            return Err(GraphError::ReleaseInvariant {
                detail: format!("`{}` is confirmed as it is published", request.id),
            });
        }
        run_publish_client(adapter, context, request, operation)
    }

    fn confirmation_window(&self, request: &ProviderRequest<'_>) -> Duration {
        registry_operation(request).map_or(Duration::ZERO, |operation| {
            visibility_window(adapter_for(request.id.package.ecosystem()), operation)
        })
    }

    fn publish(
        &self,
        context: &ProviderContext<'_>,
        request: &ProviderRequest<'_>,
        _effect: &EffectAuthorization<'_>,
    ) -> Result<ExactEvidence, GraphError> {
        let operation = registry_operation(request)?;
        let adapter = adapter_for(request.id.package.ecosystem());
        run_publish_client(adapter, context, request, operation)?;
        // Neither a zero exit nor the client's "already exists" text is a
        // receipt: a yanked version is not the version this intent authorized,
        // so only an exact observation may satisfy the operation.
        let confirmed = adapter.confirm(context, request.id, operation, request.artifacts)?;
        let waited = visibility_window(adapter, operation);
        confirmed
            .exact_evidence()
            .ok_or_else(|| GraphError::RegistryPublishUnconfirmed {
                package: operation.package_name.clone(),
                version: operation.version.clone(),
                waited,
            })
    }
}

/// Adopting a version that is already published is by design (a rerun finishes a half-done release), but a version
/// whose registry entry names another repository is more likely someone else's package. Warns, never blocks.
fn warn_if_foreign_repository(
    adapter: &dyn RegistryEcosystem,
    context: &ProviderContext<'_>,
    id: &ReleaseOperationId,
    operation: &RegistryPublishOperation,
) {
    let Some(origin) = context.origin_destinations() else {
        return;
    };
    let registry_repository = adapter.repository(context, operation);
    if let Some(warning) = repository::foreign_repository_warning(
        &id.package.to_string(),
        operation.version.render(),
        registry_repository.as_deref(),
        origin,
    ) {
        crate::note::advise(&mut std::io::stderr(), format_args!("{warning}\n"));
    }
}

/// Warns, never blocks, when the adopted version's bytes are not the ones this release builds: a rebuild is not
/// guaranteed to reproduce them, so failing would leave a half-published release unfinishable.
fn warn_if_different_bytes(
    adapter: &dyn RegistryEcosystem,
    context: &ProviderContext<'_>,
    id: &ReleaseOperationId,
    operation: &RegistryPublishOperation,
    artifacts: Option<&VerifiedArtifactManifest<'_>>,
) {
    if adapter.holds_different_bytes(context, operation, artifacts) {
        crate::note::advise(
            &mut std::io::stderr(),
            format_args!(
                "warning: {} {} is already published with different content than this release builds. It was \
                 adopted as is; compare the registry's copy before trusting it.\n",
                id.package,
                operation.version.render()
            ),
        );
    }
}

/// Runs the ecosystem's publish client. A failed publish stops here; a published and an already-existing version are
/// both left for the confirmation.
fn run_publish_client(
    adapter: &dyn RegistryEcosystem,
    context: &ProviderContext<'_>,
    request: &ProviderRequest<'_>,
    operation: &RegistryPublishOperation,
) -> Result<(), GraphError> {
    let output = adapter.publish(context, request.id, operation, request.artifacts)?;
    adapter
        .classify(&output)
        .map(|_outcome| ())
        .map_err(|source| GraphError::Registry {
            package: operation.package_name.clone(),
            source,
        })
}

fn proceed() -> ReleasePreflight {
    ReleasePreflight::Proceed {
        proof: ProviderObservationV1::Absent
            .absent_proof()
            .expect("an absent observation mints an absent proof"),
    }
}

fn registry_operation<'a>(request: &ProviderRequest<'a>) -> Result<&'a RegistryPublishOperation, GraphError> {
    match request.operation {
        PreparedOperation::RegistryPublish(operation) => Ok(operation),
        _ => Err(wrong_role(request.id, "registry publish")),
    }
}

/// The one registry observation used by preflight and post-publish
/// confirmation, so the two can never disagree.
fn registry_observation<A: RegistryEcosystem + ?Sized>(
    adapter: &A,
    context: &ProviderContext<'_>,
    operation: &RegistryPublishOperation,
) -> Result<ProviderObservationV1, GraphError> {
    policy::retry_observation_within(context.sleeper(), context.patience(), || {
        adapter.observe_once(context, operation)
    })
}

/// The longest one publish command may run: the registry's configured `publish-timeout`, else the default.
fn publish_timeout(operation: &RegistryPublishOperation) -> Duration {
    operation.registry.publish_timeout.unwrap_or(timeouts::PUBLISH)
}

/// How long this publish's version may take to show up: the registry's configured `confirm-timeout`, else the default.
fn visibility_window<A: RegistryEcosystem + ?Sized>(adapter: &A, operation: &RegistryPublishOperation) -> Duration {
    operation
        .registry
        .confirm_timeout
        .unwrap_or_else(|| adapter.visibility_window())
}

/// The same observation, but an absence is treated as index-propagation lag
/// rather than an answer, for up to the registry's visibility window: this only
/// runs after a publish client reported the version as published or already there.
fn confirmed_registry_observation<A: RegistryEcosystem + ?Sized>(
    adapter: &A,
    context: &ProviderContext<'_>,
    operation: &RegistryPublishOperation,
) -> Result<ProviderObservationV1, GraphError> {
    policy::retry_within_window(context.sleeper(), visibility_window(adapter, operation), || {
        Ok(match adapter.observe_once(context, operation)? {
            Attempt::Settled(ProviderObservationV1::Absent) => Attempt::Transient {
                value: ProviderObservationV1::Absent,
                retry_after: None,
            },
            settled_or_transient => settled_or_transient,
        })
    })
}

/// One ecosystem's registry client. This is the single place the release path
/// branches on [`Ecosystem`]: adding a registry means adding an adapter here,
/// not another match in preflight, dispatch, or confirmation.
pub(crate) trait RegistryEcosystem {
    /// How long a version this run just published may take to appear on the read path the observation uses, when the
    /// registry configures no `confirm-timeout`.
    fn visibility_window(&self) -> Duration;

    /// The publish child's environment: the credentials in `env` the publish client reads, resolved into one choice.
    fn publisher_environment(
        &self,
        operation: &RegistryPublishOperation,
        env: &dyn CredentialEnv,
    ) -> Vec<(String, String)>;

    /// Whether a publish here is complete once the version is visible, so the run can issue the next publish while
    /// this one propagates. Not true where completion is more than visibility: PyPI compares a whole file set.
    fn defers_confirmation(&self) -> bool {
        false
    }

    /// The repository the registry says this published version belongs to. Best effort: a registry that records
    /// none, or a read that fails, is `None`.
    fn repository(&self, _context: &ProviderContext<'_>, _operation: &RegistryPublishOperation) -> Option<String> {
        None
    }

    /// Whether the registry's published copy of this version differs from the bytes this release builds. `false` when
    /// that cannot be told. PyPI answers `false`: its preflight already fails on a differing file.
    fn holds_different_bytes(
        &self,
        context: &ProviderContext<'_>,
        operation: &RegistryPublishOperation,
        artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> bool;

    /// One observation attempt.
    fn observe_once(
        &self,
        context: &ProviderContext<'_>,
        operation: &RegistryPublishOperation,
    ) -> Result<Attempt<ProviderObservationV1>, GraphError>;

    /// Runs the publish client and returns the output that decides the outcome.
    fn publish(
        &self,
        context: &ProviderContext<'_>,
        id: &ReleaseOperationId,
        operation: &RegistryPublishOperation,
        artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<CommandOutput, GraphError>;

    fn classify(&self, output: &CommandOutput) -> Result<PublishOutcome, RegistryError>;

    /// What the one fresh pre-effect observation authorizes.
    fn preflight(
        &self,
        context: &ProviderContext<'_>,
        id: &ReleaseOperationId,
        operation: &RegistryPublishOperation,
        _artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<ReleasePreflight, GraphError> {
        let observation = registry_observation(self, context, operation)?;
        preflight_from_observation(observation, id, RemoteConflict::RegistryVersionDiffers)
    }

    /// The observation that lets a finished publish be recorded. The client reported the version published or already
    /// there, so a registry that does not show it yet is lagging, and is waited on.
    fn confirm(
        &self,
        context: &ProviderContext<'_>,
        _id: &ReleaseOperationId,
        operation: &RegistryPublishOperation,
        _artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<ProviderObservationV1, GraphError> {
        confirmed_registry_observation(self, context, operation)
    }
}

/// The repository the registry records for a published version of this package, if it records one and can be read.
pub(crate) fn recorded_repository(
    context: &ProviderContext<'_>,
    ecosystem: Ecosystem,
    operation: &RegistryPublishOperation,
) -> Option<String> {
    adapter_for(ecosystem).repository(context, operation)
}

/// The production adapter set, keyed by ecosystem.
pub(crate) fn adapter_for(ecosystem: Ecosystem) -> &'static dyn RegistryEcosystem {
    match ecosystem {
        Ecosystem::Cargo => &CargoRegistry,
        Ecosystem::Npm => &NpmRegistry,
        Ecosystem::Pypi => &PypiRegistry,
    }
}

/// Runs an [`registry_argv::Argv`] built by the pure argv layer. This is the
/// only place an adapter touches [`callisto_model::CommandRunner`] --
/// everything about *what* to run was already decided by `registry_argv`.
fn run_argv(
    context: &ProviderContext<'_>,
    argv: &registry_argv::Argv,
    timeout: Duration,
) -> Result<CommandOutput, GraphError> {
    let args: Vec<&str> = argv.args.iter().map(String::as_str).collect();
    Ok(context
        .runner()
        .run_with_timeout(&argv.program, &args, &argv.cwd, timeout)?)
}

/// Runs a publish client with the adapter's credentials set on that child alone.
fn run_publish_argv<A: RegistryEcosystem + ?Sized>(
    adapter: &A,
    context: &ProviderContext<'_>,
    operation: &RegistryPublishOperation,
    argv: &registry_argv::Argv,
) -> Result<CommandOutput, GraphError> {
    let values = adapter.publisher_environment(operation, &ProcessEnv);
    let env: Vec<(&str, &str)> = values
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let args: Vec<&str> = argv.args.iter().map(String::as_str).collect();
    Ok(context.runner().run_with_timeout_publisher(
        &argv.program,
        &args,
        &argv.cwd,
        publish_timeout(operation),
        &env,
    )?)
}

fn run_build_argv(context: &ProviderContext<'_>, argv: &registry_argv::Argv) -> Result<CommandOutput, GraphError> {
    let args: Vec<&str> = argv.args.iter().map(String::as_str).collect();
    Ok(context.runner().run_with_timeout_env_filtered(
        &argv.program,
        &args,
        &argv.cwd,
        timeouts::PUBLISH,
        callisto_model::CredentialPolicy::build_withheld(),
    )?)
}

fn transient(
    cause: ProviderIndeterminateCause,
    retry_after: Option<std::time::Duration>,
) -> Attempt<ProviderObservationV1> {
    Attempt::Transient {
        value: ProviderObservationV1::Indeterminate { cause },
        retry_after,
    }
}

fn settled(observation: ProviderObservationV1) -> Attempt<ProviderObservationV1> {
    Attempt::Settled(observation)
}

/// Builds the sdist and wheel of a Python publish into `outdir`, for a build job that seals them.
pub(crate) fn build_python_into(
    context: &ProviderContext<'_>,
    operation: &RegistryPublishOperation,
    outdir: &std::path::Path,
) -> Result<(), GraphError> {
    PypiRegistry::build_into(context, operation, outdir)
}

/// Compiles the crates of one Cargo workspace by packaging them in one call, with registry credentials withheld.
/// Dependencies are fetched first with the registry tokens, so a private registry that requires authentication still
/// serves them; the package step then runs project code offline without any token, falling back to a token-free online
/// `cargo package --locked` only when Cargo reports an offline cache miss (such as an already-published sibling omitted
/// from the workspace fetch).
pub(crate) fn package_cargo_workspace(
    context: &ProviderContext<'_>,
    workspace_dir: &std::path::Path,
    crates: &[String],
) -> Result<(), GraphError> {
    let fetch = registry_argv::cargo_fetch_argv(workspace_dir);
    succeeded(&fetch, run_argv(context, &fetch, timeouts::PUBLISH)?)?;
    let offline = registry_argv::cargo_package_argv(workspace_dir, crates);
    let output = run_build_argv(context, &offline)?;
    if output.exit_code != Some(0) && is_offline_cache_miss(&output.stderr) {
        let online = registry_argv::cargo_package_online_argv(workspace_dir, crates);
        return succeeded(&online, run_build_argv(context, &online)?);
    }
    succeeded(&offline, output)
}

fn is_offline_cache_miss(stderr: &str) -> bool {
    stderr.contains("--offline") || stderr.contains("offline mode")
}

fn succeeded(argv: &registry_argv::Argv, output: CommandOutput) -> Result<(), GraphError> {
    if output.exit_code != Some(0) {
        return Err(GraphError::ReleaseCommand {
            program: argv.program.clone(),
            args: argv.args.clone(),
            failure: CommandFailure::NonZeroExit { output },
        });
    }
    Ok(())
}

/// Packs the tarball of an npm publish into `outdir`, for a pack job that seals it.
pub(crate) fn pack_npm_into(
    context: &ProviderContext<'_>,
    operation: &RegistryPublishOperation,
    outdir: &std::path::Path,
) -> Result<PathBuf, GraphError> {
    NpmRegistry::pack_into(context, operation, outdir)
}

/// An environment variable's value, or `None` when unset or empty: an empty credential must not reach a tool.
fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// The variables a publisher's credentials are resolved from: the process environment, or a test's.
pub(crate) trait CredentialEnv {
    /// One variable's value, `None` when unset, not Unicode or empty.
    fn var(&self, name: &str) -> Option<String>;

    /// Every variable, for a name the publish client matches case-insensitively.
    fn vars(&self) -> Vec<(std::ffi::OsString, std::ffi::OsString)>;
}

/// GitHub's request for the job's OIDC token, which only a publisher is handed: trusted publishing and provenance.
pub(super) struct IdentityTokenRequest {
    token: Option<String>,
    url: Option<String>,
}

impl IdentityTokenRequest {
    fn resolve(env: &dyn CredentialEnv) -> Self {
        Self {
            token: env.var("ACTIONS_ID_TOKEN_REQUEST_TOKEN"),
            url: env.var("ACTIONS_ID_TOKEN_REQUEST_URL"),
        }
    }

    fn into_env(self) -> impl Iterator<Item = (String, String)> {
        let Self { token, url } = self;
        let named = |name: &str, value: Option<String>| value.map(|value| (name.to_owned(), value));
        named("ACTIONS_ID_TOKEN_REQUEST_TOKEN", token)
            .into_iter()
            .chain(named("ACTIONS_ID_TOKEN_REQUEST_URL", url))
    }
}

struct ProcessEnv;

impl CredentialEnv for ProcessEnv {
    fn var(&self, name: &str) -> Option<String> {
        env_value(name)
    }

    fn vars(&self) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        std::env::vars_os().collect()
    }
}

mod cargo;
mod npm;
mod pypi;

use cargo::*;
use npm::*;
use pypi::*;

#[cfg(test)]
mod pypi_file_set_tests;
#[cfg(test)]
mod tests;
