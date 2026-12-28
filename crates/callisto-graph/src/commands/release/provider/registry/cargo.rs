//! The cargo registry adapter: how a cargo publish is observed, classified and run.

use super::*;

pub(super) struct CargoRegistry;

/// The single registry token `cargo publish` needs for `registry_key` (`None` for crates.io), matched ASCII
/// case-insensitively against `vars`.
pub(super) fn cargo_publisher_token(
    registry_key: Option<&str>,
    vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Option<(String, String)> {
    let target = callisto_model::CredentialPolicy::cargo_registry_token_env(registry_key);
    let mut fallback = None;
    for (name, value) in vars {
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.eq_ignore_ascii_case(&target) {
            continue;
        }
        let Ok(value) = value.into_string() else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        if name == target {
            return Some((target, value));
        }
        if fallback.is_none() {
            fallback = Some((target.clone(), value));
        }
    }
    fallback
}

pub(super) fn run_cargo_publish_argv(
    context: &ProviderContext<'_>,
    argv: &registry_argv::Argv,
    registry_key: Option<&str>,
    timeout: Duration,
) -> Result<CommandOutput, GraphError> {
    let token = cargo_publisher_token(registry_key, std::env::vars_os());
    let env: Vec<(&str, &str)> = token
        .as_ref()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .into_iter()
        .collect();
    let args: Vec<&str> = argv.args.iter().map(String::as_str).collect();
    Ok(context
        .runner()
        .run_with_timeout_publisher(&argv.program, &args, &argv.cwd, timeout, &env)?)
}

/// The observation argv: `cargo info NAME@VERSION --registry REGISTRY`.
///
/// `--registry` is never omitted. Without it `cargo info` resolves the local
/// workspace and reports an unpublished member's on-disk version as published
/// (`version: X (from ./)`), which is the defect this observation exists to
/// avoid; with it, cargo reads only the named registry.
///
/// `net.retry=0` must precede `info` (cargo ignores it after the subcommand):
/// callisto's bounded retry owns retrying, and cargo's own backoff inside each
/// attempt made an unreachable registry take ~11s per attempt.
pub(super) fn cargo_info_args<'a>(spec: &'a str, registry: &'a str) -> [&'a str; 6] {
    ["--config", "net.retry=0", "info", spec, "--registry", registry]
}

impl RegistryEcosystem for CargoRegistry {
    fn ecosystem(&self) -> Ecosystem {
        Ecosystem::Cargo
    }

    fn repository(&self, context: &ProviderContext<'_>, operation: &RegistryPublishOperation) -> Option<String> {
        let spec = format!("{}@{}", operation.package_name, operation.version.render());
        let registry = operation.registry.key.as_str();
        let args = cargo_info_args(&spec, registry);
        let cwd = registry_argv::cargo_workspace_dir(context.root(), &operation.package_dir).ok()?;
        let output = run_observation(
            context.runner(),
            programs::CARGO,
            &args,
            &cwd,
            timeouts::REGISTRY_QUERY,
            true,
        )
        .ok()?
        .ok()?;
        output
            .success()
            .then(|| cargo_info_repository(&output.stdout))
            .flatten()
    }

    /// Runs from the package's Cargo workspace directory, so the same `.cargo/config.toml`
    /// registry definitions and credentials the publish effect uses apply --
    /// private registries and their auth are cargo's business, not ours.
    fn observe_once(
        &self,
        context: &ProviderContext<'_>,
        operation: &RegistryPublishOperation,
    ) -> Result<Attempt<ProviderObservationV1>, GraphError> {
        let spec = format!("{}@{}", operation.package_name, operation.version.render());
        let registry = operation.registry.key.as_str();
        let args = cargo_info_args(&spec, registry);
        let cwd = registry_argv::cargo_workspace_dir(context.root(), &operation.package_dir)?;
        let output = match run_observation(
            context.runner(),
            programs::CARGO,
            &args,
            &cwd,
            timeouts::REGISTRY_QUERY,
            true,
        )? {
            Ok(output) => output,
            Err(_unavailable) => return Ok(transient(ProviderIndeterminateCause::CommandFailed, None)),
        };
        Ok(classify_cargo_info(&output, &spec, &operation.version))
    }

    fn publish(
        &self,
        context: &ProviderContext<'_>,
        _id: &ReleaseOperationId,
        operation: &RegistryPublishOperation,
        _artifacts: Option<&VerifiedArtifactManifest<'_>>,
    ) -> Result<CommandOutput, GraphError> {
        // The CI route follows a credential-free `cargo package` of every crate, so it compiles nothing with the token.
        let verification = match context.route() {
            PublishRoute::Ci => registry_argv::CargoVerification::PackagedElsewhere,
            PublishRoute::Local => registry_argv::CargoVerification::Build,
        };
        let registry_key =
            (operation.registry.key.as_str() != RegistryKey::CRATES_IO).then(|| operation.registry.key.as_str());
        let argv = registry_argv::cargo_publish_argv(
            context.root(),
            &operation.package_dir,
            &operation.package_name,
            &operation.version,
            registry_key,
            verification,
        )?;
        run_cargo_publish_argv(context, &argv, registry_key, publish_timeout(operation))
    }

    fn classify(&self, output: &CommandOutput) -> Result<PublishOutcome, RegistryError> {
        registry_argv::classify_cargo_output(output)
    }
}

/// Classifies one real `cargo info` run. There is no `--json`, so the two
/// answers cargo actually proves are read from its exit code and its text:
///
/// - exit 0 with a `version: VERSION` line for the requested version: `Exact`.
///   `cargo info` reports neither the index checksum nor the yank flag, so the
///   evidence says `None` for both rather than inventing them.
/// - exit 101 with ``could not find `NAME@VERSION` ``: `Absent`.
/// - anything else -- another exit code, another message (a network failure
///   prints ``failed to load source for dependency``), or a zero exit with no
///   matching version line: transient `Indeterminate`, retried by the bounded
///   policy. An unreachable registry must never read as an absence.
///
/// A *yanked* version reads as `Absent`, because `cargo info` cannot see yanks
/// and answers "could not find" for one. That fails closed rather than open:
/// the publish attempt that follows is refused by the registry, and since only
/// an `Exact` observation may satisfy an operation, the run ends in the typed
/// `RegistryPublishUnconfirmed` error instead of a receipt.
pub(super) fn classify_cargo_info(
    output: &CommandOutput,
    spec: &str,
    version: &Version,
) -> Attempt<ProviderObservationV1> {
    if output.success() {
        return if reports_version(&output.stdout, version) {
            settled(ProviderObservationV1::Exact {
                evidence: ProviderEvidenceV1::RegistryVersion {
                    version: version.clone(),
                    checksum: None,
                    yanked: None,
                },
            })
        } else {
            transient(ProviderIndeterminateCause::MalformedResponse, None)
        };
    }
    if output.exit_code == Some(101) && output.stderr.contains(&format!("could not find `{spec}`")) {
        return settled(ProviderObservationV1::Absent);
    }
    transient(ProviderIndeterminateCause::CommandFailed, None)
}

/// The value of the `repository:` line `cargo info` prints, if the crate has one.
pub(super) fn cargo_info_repository(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("repository:"))
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Whether cargo's `version: X ...` line names exactly the requested version.
pub(super) fn reports_version(stdout: &str, version: &Version) -> bool {
    stdout.lines().any(|line| {
        line.trim()
            .strip_prefix("version: ")
            .and_then(|rest| rest.strip_prefix(version.render()))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    })
}
