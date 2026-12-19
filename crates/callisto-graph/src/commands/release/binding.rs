//! Canonical, credential-free registry and Git destinations.
//!
//! Every release effect is routed through a binding produced here, so no
//! caller-supplied endpoint or credential can reach a provider.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use callisto_model::{
    CanonicalTranscript, CommandError, CommandRunner, Ecosystem, GitHubRepository, GitHubRepositoryParseError,
    PackageId, PublishTarget, RegistryBindingDigest, RegistryKey, SemanticInputDigest,
};

use crate::error::{OriginRefusal, ShownRegistry};
use crate::registry_endpoint::{
    canonical_registry_url, split_routes_digest, url_parse_error_reason, RegistryBindingV1,
};
use crate::{DependencyResolver, GraphError, Workspace};

use super::provider::policy::{programs, run_observation, timeouts};
use super::StaleReason;

/// Credential-free, canonical registry routing. `endpoint` is populated only
/// after parsing rejects userinfo, query, and fragments, so a later executor
/// cannot recover credentials from this capability.
#[derive(Debug)]
pub(crate) struct PreparedRegistryBinding {
    pub(crate) key: RegistryKey,
    pub(crate) endpoint: Option<String>,
    /// Where uploads go when that differs from `endpoint` (a PyPI index that is not also its upload route).
    pub(crate) publish_endpoint: Option<String>,
    pub(crate) identity: RegistryBindingDigest,
    /// How long a version this run published may take to appear; execution policy, so not part of `identity`.
    pub(crate) confirm_timeout: Option<std::time::Duration>,
    /// The longest one publish command may run; execution policy, so not part of `identity`.
    pub(crate) publish_timeout: Option<std::time::Duration>,
}

impl PreparedRegistryBinding {
    /// The endpoint an upload is sent to: the separate upload route if one is bound, else the index.
    pub(crate) fn upload_endpoint(&self) -> Option<&str> {
        self.publish_endpoint.as_deref().or(self.endpoint.as_deref())
    }
}

/// Where `git push origin` sends a release tag: every push URL Git resolves for `origin`, exactly as Git rewrote it.
/// The URLs stay in this non-serializable capability; only their digest enters each tag-producing package fingerprint.
#[derive(Clone, Debug)]
pub(crate) struct PreparedGitRemote {
    destinations: Vec<String>,
    /// `origin`'s URLs and every URL rewrite, as read when the destinations were resolved.
    resolved_from: OriginConfig,
    pub(crate) identity: SemanticInputDigest,
    /// The forge repository the destinations name, kept apart from the transport URLs.
    pub(crate) github_repository: Option<GitHubRepository>,
    routes: Arc<OnceLock<ReadRoutes>>,
}

impl PartialEq for PreparedGitRemote {
    fn eq(&self, other: &Self) -> bool {
        self.destinations == other.destinations && self.resolved_from == other.resolved_from
    }
}

impl Eq for PreparedGitRemote {}

/// The `remote.origin.url`/`pushurl` and `url.*.insteadOf`/`pushInsteadOf` entries, plus any remote named like
/// [`READ_TOKEN`], in Git's order.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OriginConfig(Vec<(String, Option<String>)>);

impl OriginConfig {
    fn urls(&self) -> impl Iterator<Item = &str> {
        let url = format!("remote.{}.url", programs::GIT_REMOTE);
        let pushurl = format!("remote.{}.pushurl", programs::GIT_REMOTE);
        self.0
            .iter()
            .filter(move |(key, _)| *key == url || *key == pushurl)
            .filter_map(|(_, value)| value.as_deref())
    }
}

/// The address a read names; each read's scratch config rewrites it, once, to one push destination.
const READ_TOKEN: &str = "callisto-read:";

/// Per destination, the `include.path=<file>` under which `git ls-remote` of [`READ_TOKEN`] reads exactly that
/// destination.
#[derive(Debug)]
struct ReadRoutes {
    _scratch: tempfile::TempDir,
    includes: Vec<Option<String>>,
}

impl PreparedGitRemote {
    /// The push URLs, in the order `git push origin` contacts them.
    pub(crate) fn destinations(&self) -> &[String] {
        &self.destinations
    }

    /// `git push origin <refspec>` with the remote's own transport settings, but only `refspec`: no mirror, followed
    /// tags or submodule pushes.
    pub(crate) fn push_args(refspec: &str) -> [&str; 7] {
        [
            "-c",
            programs::GIT_REMOTE_NOT_MIRROR,
            "push",
            "--no-follow-tags",
            "--recurse-submodules=no",
            programs::GIT_REMOTE,
            refspec,
        ]
    }

    /// `git ls-remote <references>` against each destination, through an address Git rewrites once to exactly that
    /// destination. `None` is a destination that could not be read.
    pub(crate) fn read_each(
        &self,
        root: &Path,
        runner: &dyn CommandRunner,
        references: &[&str],
    ) -> Result<Vec<Option<String>>, GraphError> {
        let routes = self.routes(root, runner)?;
        let mut read = Vec::with_capacity(routes.includes.len());
        for include in &routes.includes {
            let Some(include) = include else {
                read.push(None);
                continue;
            };
            let mut args = vec!["-c", include.as_str(), "ls-remote", READ_TOKEN];
            args.extend_from_slice(references);
            let observed = run_observation(runner, programs::GIT, &args, root, timeouts::GIT_LS_REMOTE, true)?;
            // A timed-out, unavailable or failed read leaves that destination unknown.
            read.push(
                observed
                    .ok()
                    .filter(|output| output.exit_code == Some(0))
                    .map(|output| output.stdout),
            );
        }
        Ok(read)
    }

    fn routes(&self, root: &Path, runner: &dyn CommandRunner) -> Result<&ReadRoutes, GraphError> {
        if let Some(routes) = self.routes.get() {
            return Ok(routes);
        }
        let built = self.build_routes(root, runner)?;
        Ok(self.routes.get_or_init(|| built))
    }

    /// One Git-written config per destination that rewrites [`READ_TOKEN`] to it, kept only when Git confirms the
    /// token then names that destination. Nothing of `origin`'s own config applies, so no fetch-only setting such as
    /// `uploadpack` can send the read where `git push origin` does not go.
    fn build_routes(&self, root: &Path, runner: &dyn CommandRunner) -> Result<ReadRoutes, GraphError> {
        let scratch = tempfile::Builder::new()
            .prefix("callisto-origin-")
            .tempdir()
            .map_err(|error| CommandError::Io {
                program: programs::GIT.to_owned(),
                message: format!("cannot create a scratch directory for reading origin: {error}"),
            })?;
        let mut includes = Vec::with_capacity(self.destinations.len());
        // A configured remote of that name would lend the read its own settings, so no read is routed at all.
        let shadowed = format!("remote.{READ_TOKEN}.");
        if self.resolved_from.0.iter().any(|(key, _)| key.starts_with(&shadowed)) {
            includes.resize(self.destinations.len(), None);
            return Ok(ReadRoutes {
                _scratch: scratch,
                includes,
            });
        }
        for (index, destination) in self.destinations.iter().enumerate() {
            let file = scratch.path().join(format!("route-{index}"));
            let Some(file_text) = file.to_str() else {
                includes.push(None);
                continue;
            };
            let key = format!("url.{destination}.insteadOf");
            let written = runner.run_quiet(
                programs::GIT,
                &["config", "-f", file_text, &key, READ_TOKEN],
                root,
                timeouts::LOCAL_GIT,
            )?;
            if !written.success() {
                includes.push(None);
                continue;
            }
            let include = format!("include.path={file_text}");
            let routed = runner.run_quiet(
                programs::GIT,
                &["-c", &include, "ls-remote", "--get-url", READ_TOKEN],
                root,
                timeouts::LOCAL_GIT,
            )?;
            let reaches = routed.success() && routed.stdout.strip_suffix('\n') == Some(destination.as_str());
            includes.push(reaches.then_some(include));
        }
        Ok(ReadRoutes {
            _scratch: scratch,
            includes,
        })
    }
}

/// The single registry-trust validator: resolves `target`'s own registry key, rejects a
/// non-https or credentialed URL, and rejects an npm `publishConfig.registry` override (package-
/// controlled data) unless it matches a `url` on an npm-kind `[registries]` entry.
pub(crate) fn prepared_registry_binding<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    target: &PublishTarget,
    package: &PackageId,
) -> Result<PreparedRegistryBinding, GraphError> {
    let key = target.registry_key().ok_or_else(|| GraphError::ReleaseInvariant {
        detail: format!("publish target `{}` has no registry key", target.config_str()),
    })?;
    let registry = workspace
        .config
        .registries
        .get(&key)
        .filter(|reg| target.ecosystem().is_none_or(|eco| reg.kind == eco))
        .ok_or_else(|| {
            if matches!(target, PublishTarget::CargoRegistry { .. }) {
                let path = workspace
                    .graph
                    .packages()
                    .find(|pkg| &pkg.id == package)
                    .and_then(|pkg| pkg.canonical_manifests().find(|m| m.ecosystem() == Ecosystem::Cargo))
                    .map(|m| m.path.clone())
                    .unwrap_or_else(|| std::path::PathBuf::from("Cargo.toml"));
                GraphError::Config(crate::error::ConfigError::InvalidPublishTarget {
                    path,
                    location: "package.publish".to_owned(),
                    value: key.as_str().to_owned(),
                })
            } else {
                GraphError::ReleaseInvariant {
                    detail: format!("unknown registry `{}`", key.as_str()),
                }
            }
        })?;
    let explicit = target.registry_override();
    // An explicit per-package index names both routes, so the registry entry's upload route does not apply.
    let publish_raw = match explicit {
        Some(_) => None,
        None => registry.publish_url.as_deref(),
    };
    let raw = explicit.or(registry.url.as_deref());
    let index = raw
        .map(|raw| canonical_registry_binding(key.as_str(), raw))
        .transpose()?;
    let publish = publish_raw
        .map(|raw| canonical_registry_binding(key.as_str(), raw))
        .transpose()?;
    if let (Some(_), Some(binding)) = (explicit, &index)
        && matches!(target, PublishTarget::Npm { .. })
        && !is_approved_npm_registry(workspace, binding)
    {
        return Err(GraphError::UntrustedNpmRegistry {
            package: package.clone(),
            registry: ShownRegistry::of(binding),
        });
    }
    let identity = match (&index, &publish) {
        (_, Some(publish)) => split_routes_digest(index.as_ref(), publish),
        (Some(index), None) => index.digest(),
        (None, None) => RegistryBindingDigest::from_normalized_binding(key.as_str().as_bytes()),
    };
    Ok(PreparedRegistryBinding {
        key,
        endpoint: index.as_ref().map(RegistryBindingV1::endpoint),
        publish_endpoint: publish.as_ref().map(RegistryBindingV1::endpoint),
        identity,
        confirm_timeout: registry.confirm_timeout,
        publish_timeout: registry.publish_timeout,
    })
}

fn is_approved_npm_registry<R: CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    binding: &RegistryBindingV1,
) -> bool {
    workspace.config.registries.values().any(|registry| {
        registry.kind == Ecosystem::Npm
            && registry
                .url
                .as_deref()
                .and_then(|url| canonical_registry_url(url).ok())
                .is_some_and(|approved| approved == *binding)
    })
}

pub(crate) fn canonical_registry_binding(registry: &str, raw: &str) -> Result<RegistryBindingV1, GraphError> {
    canonical_registry_url(raw).map_err(|reason| GraphError::UnsafeRegistryBinding {
        registry: registry.to_string(),
        reason,
    })
}

/// Maps a [`GitHubRepositoryParseError`] to a specific, static reason `origin` is not hosted, shown in
/// [`GraphError::UnsafeGitRemote`], rather than discarding it behind one generic message.
fn github_repository_parse_error_reason(error: &GitHubRepositoryParseError) -> &'static str {
    match error {
        GitHubRepositoryParseError::MissingSeparator { .. } => "GitHub remote path must be in owner/repo form",
        GitHubRepositoryParseError::TooManyParts { .. } => "GitHub remote path has more than one `/`",
        GitHubRepositoryParseError::InvalidOwner { .. } => "GitHub owner name is invalid",
        GitHubRepositoryParseError::InvalidRepo { .. } => "GitHub repository name is invalid",
        GitHubRepositoryParseError::DotComponent { .. } => "GitHub owner or repository is a dot component",
        #[allow(unreachable_patterns)]
        _ => "GitHub owner or repository name is invalid",
    }
}

/// `origin`'s push destinations, read and checked once: every release, preview and `init` decision reads this value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// No `origin`, or one without a push URL.
    Missing,
    /// A remote tags and the forge repository can bind to.
    Hosted(PreparedGitRemote),
    /// Anything else, such as a local path: only the fixed reason is kept, never the text, so no diagnostic can echo it.
    NotHosted(&'static str),
}

impl Origin {
    /// Every URL `git push origin` would push to, as Git rewrites them, each checked as a hosted destination.
    pub(crate) fn read(root: &Path, runner: &dyn CommandRunner) -> Result<Self, GraphError> {
        let Some(resolved_from) = read_origin_config(root, runner)? else {
            return Ok(Self::Missing);
        };
        // Git keeps a line break as part of the URL, and `get-url` would print it as two destinations.
        if resolved_from.urls().any(|url| url.contains(['\r', '\n'])) {
            return Ok(Self::NotHosted("URL contains a line break"));
        }
        // A missing `origin` is an answer, not a failure: probe quietly so git's "No such remote" never prints.
        let output = runner.run_quiet(
            programs::GIT,
            &["remote", "get-url", "--push", "--all", programs::GIT_REMOTE],
            root,
            timeouts::LOCAL_GIT,
        )?;
        if !output.success() {
            return Ok(Self::Missing);
        }
        let printed = output.stdout.strip_suffix('\n').unwrap_or(&output.stdout);
        // A rewrite base can hold a carriage return, which then reaches the rewritten URL.
        if printed.contains('\r') {
            return Ok(Self::NotHosted("URL contains a line break"));
        }
        if printed.is_empty() {
            return Ok(Self::Missing);
        }
        let destinations: Vec<String> = printed.split('\n').map(str::to_owned).collect();
        let mut github_repository: Option<GitHubRepository> = None;
        let mut transcript = CanonicalTranscript::semantic_input_v1();
        for destination in &destinations {
            match checked_destination(destination) {
                Err(reason) => return Ok(Self::NotHosted(reason)),
                Ok(Some(repository)) if github_repository.as_ref().is_some_and(|known| *known != repository) => {
                    return Ok(Self::NotHosted("push URLs name different GitHub repositories"));
                }
                Ok(Some(repository)) => github_repository = Some(repository),
                Ok(None) => {}
            }
            transcript.push_str("gitRemote.destination", destination);
        }
        Ok(Self::Hosted(PreparedGitRemote {
            destinations,
            resolved_from,
            identity: SemanticInputDigest::from_transcript(&transcript),
            github_repository,
            routes: Arc::default(),
        }))
    }

    /// A real release: only a hosted remote.
    pub(crate) fn required(self) -> Result<PreparedGitRemote, GraphError> {
        self.optional()?.ok_or(GraphError::UnsafeGitRemote {
            refusal: OriginRefusal::NoPushUrl,
        })
    }

    /// A real run that works without a remote: none, or a hosted one.
    pub(crate) fn optional(self) -> Result<Option<PreparedGitRemote>, GraphError> {
        match self {
            Self::Missing => Ok(None),
            Self::Hosted(remote) => Ok(Some(remote)),
            Self::NotHosted(reason) => Err(GraphError::UnsafeGitRemote {
                refusal: OriginRefusal::NotHosted { reason },
            }),
        }
    }

    /// Why a preview cannot bind tags: `None` for a hosted remote.
    pub(crate) fn refusal(&self) -> Option<OriginRefusal> {
        match self {
            Self::Hosted(_) => None,
            Self::Missing => Some(OriginRefusal::NoPushUrl),
            Self::NotHosted(reason) => Some(OriginRefusal::NotHosted { reason }),
        }
    }

    /// A preview: a remote that is not hosted reads exactly like no remote.
    pub(crate) fn preview(self) -> Option<PreparedGitRemote> {
        match self {
            Self::Hosted(remote) => Some(remote),
            Self::Missing | Self::NotHosted(_) => None,
        }
    }
}

/// `origin`'s URLs and every URL rewrite, or `None` when `origin` has neither a `url` nor a `pushurl` (Git would then
/// use the name `origin` as a path).
fn read_origin_config(root: &Path, runner: &dyn CommandRunner) -> Result<Option<OriginConfig>, GraphError> {
    let pattern = format!(
        r"^remote\.{}\.(url|pushurl)$|^url\..*\.(insteadof|pushinsteadof)$|^remote\.{READ_TOKEN}\.",
        programs::GIT_REMOTE
    );
    let output = runner.run_quiet(
        programs::GIT,
        &["config", "-z", "--get-regexp", &pattern],
        root,
        timeouts::LOCAL_GIT,
    )?;
    if !output.success() {
        return Ok(None);
    }
    let entries: Vec<(String, Option<String>)> = output
        .stdout
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .map(|entry| match entry.split_once('\n') {
            Some((key, value)) => (key.to_owned(), Some(value.to_owned())),
            None => (entry.to_owned(), None),
        })
        .collect();
    let config = OriginConfig(entries);
    let has_url = config.urls().next().is_some();
    Ok(has_url.then_some(config))
}

/// Refuses unless `origin`'s URLs and rewrites are still exactly those the intent was resolved from.
pub(crate) fn recheck_git_remote(
    root: &Path,
    runner: &dyn CommandRunner,
    expected: &PreparedGitRemote,
) -> Result<(), GraphError> {
    let Some(current) = read_origin_config(root, runner)? else {
        return Err(GraphError::UnsafeGitRemote {
            refusal: OriginRefusal::NoPushUrl,
        });
    };
    if current != expected.resolved_from {
        return Err(GraphError::ReleaseIntentStale {
            reason: StaleReason::git_remote_changed(),
        });
    }
    Ok(())
}

/// The strict check behind [`Origin::Hosted`]: a credential-free `https://` or `ssh://git@` URL with an owner and
/// repository, or `git@host:owner/repo`. Returns the GitHub repository it names, if any; the URL itself is never
/// rewritten, since it is the destination.
fn checked_destination(raw: &str) -> Result<Option<GitHubRepository>, &'static str> {
    // URL parsing drops tabs and trims spaces that Git keeps, so the parsed repository would not be the destination.
    if raw.contains(|character: char| character.is_control() || character.is_whitespace()) {
        return Err("URL contains whitespace or a control character");
    }
    let ssh_url = if raw.starts_with("git@") && !raw.contains("//") {
        let (host, path) = raw
            .strip_prefix("git@")
            .and_then(|value| value.split_once(':'))
            .ok_or("invalid SSH remote syntax")?;
        format!("ssh://git@{host}/{path}")
    } else {
        raw.to_string()
    };
    let parsed = url::Url::parse(&ssh_url).map_err(url_parse_error_reason)?;
    if parsed.cannot_be_a_base() || parsed.host_str().is_none() {
        return Err("URL must have an authority");
    }
    // Git reads `https:host/path` as SSH shorthand for the host `https`, so only the literal forms name the parsed URL.
    if !matches!(parsed.scheme(), "https" | "ssh")
        || !(raw.starts_with("git@") || raw.starts_with(&format!("{}://", parsed.scheme())))
    {
        return Err("URL scheme must be HTTPS or SSH");
    }
    if parsed.password().is_some() || parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("credentials, query strings, and fragments are forbidden");
    }
    if parsed.scheme() == "https" && !parsed.username().is_empty() {
        return Err("HTTPS userinfo is forbidden");
    }
    if parsed.scheme() == "ssh" && parsed.username() != "git" {
        return Err("SSH remotes must use the git account");
    }
    let mut components = parsed.path_segments().ok_or("remote path is invalid")?;
    let owner = components
        .next()
        .filter(|value| !value.is_empty())
        .ok_or("remote path must name an owner and repository")?;
    let repository = components
        .next()
        .filter(|value| !value.is_empty())
        .ok_or("remote path must name an owner and repository")?;
    if components.next().is_some() || owner == "." || owner == ".." || repository == "." || repository == ".." {
        return Err("remote path must contain exactly an owner and repository");
    }
    if repository.strip_suffix(".git").unwrap_or(repository).is_empty() {
        return Err("repository name is empty");
    }
    if !parsed
        .host_str()
        .expect("validated authority")
        .eq_ignore_ascii_case("github.com")
    {
        return Ok(None);
    }
    GitHubRepository::parse(&format!("{owner}/{repository}"))
        .map(Some)
        .map_err(|error| github_repository_parse_error_reason(&error))
}

#[cfg(test)]
mod tests;
