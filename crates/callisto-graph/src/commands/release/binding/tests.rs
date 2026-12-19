use super::*;

#[test]
fn registry_binding_rejects_credentials_and_ambiguous_routing() {
    for value in [
        "https://token@registry.example.test/index",
        "https://registry.example.test/index?token=secret",
        "https://registry.example.test/index#fragment",
    ] {
        assert!(
            canonical_registry_binding("test", value).is_err(),
            "{value} must be rejected"
        );
    }
}

#[test]
fn registry_binding_normalizes_host_and_default_port_without_retaining_url() {
    let explicit = canonical_registry_binding("test", "HTTPS://Registry.Example.Test:443/a/../index").unwrap();
    let implicit = canonical_registry_binding("test", "https://registry.example.test/index").unwrap();
    assert_eq!(explicit, implicit);
    assert_eq!(explicit.host, "registry.example.test");
    assert_eq!(explicit.effective_port, Some(443));
    assert_eq!(explicit.path, "/index");
}

/// Answers `git remote get-url` with a failure (no `origin`) and records
/// whether the probe went through the live-echoing `run_with_timeout` path
/// or the quiet one -- `Origin::read` must never let git's own
/// "No such remote" reach the terminal for this expected, common case.
struct NoRemote {
    used_live_echo: std::sync::atomic::AtomicBool,
}

impl NoRemote {
    fn new() -> Self {
        Self {
            used_live_echo: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn failing_output() -> callisto_model::CommandOutput {
        callisto_model::CommandOutput {
            exit_code: Some(2),
            stdout: String::new(),
            stderr: "error: No such remote 'origin'".to_string(),
        }
    }
}

impl callisto_model::CommandRunner for NoRemote {
    fn run(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        Ok(Self::failing_output())
    }

    fn run_with_timeout(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
        _timeout: std::time::Duration,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.used_live_echo.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(Self::failing_output())
    }

    fn run_quiet(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
        _timeout: std::time::Duration,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        Ok(Self::failing_output())
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &std::path::Path,
        _stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.run(program, args, cwd)
    }
}

#[test]
fn origin_probes_quietly_when_origin_is_missing() {
    let runner = NoRemote::new();
    let origin = Origin::read(Path::new("."), &runner).unwrap();
    assert_eq!(origin, Origin::Missing);
    assert!(matches!(origin.required(), Err(GraphError::UnsafeGitRemote { .. })));
    assert!(
        !runner.used_live_echo.load(std::sync::atomic::Ordering::SeqCst),
        "Origin::read must probe via run_quiet, not the live-echoing run_with_timeout"
    );
}

fn repository_with_origin(url: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    callisto_fixtures::git::init_repo(dir.path());
    callisto_fixtures::git::run_git(dir.path(), &["remote", "add", "origin", url]);
    dir
}

/// `origin` as read from a real repository whose only URL is `url`.
fn origin_of(url: &str) -> Origin {
    Origin::read(repository_with_origin(url).path(), &callisto_fixtures::git::GitRunner).unwrap()
}

fn prepared_git_remote(root: &Path, runner: &dyn CommandRunner) -> Result<PreparedGitRemote, GraphError> {
    Origin::read(root, runner)?.required()
}

#[test]
fn a_refused_origin_never_echoes_the_remote() {
    for raw in [
        "https://user:pw@github.com/o/r.git?token=t#f",
        "ssh://deploy@example.test/o/r.git",
        "http://github.com/o/r.git",
        "remotes/origin.git",
        "https://user:secret@host:99999/x.git",
    ] {
        let error = origin_of(raw).optional().unwrap_err();
        assert!(
            error.to_string().contains("`origin` is not a hosted remote: "),
            "{error}"
        );
        assert!(error.to_string().contains("(use an https://"), "{error}");
        for text in [error.to_string(), format!("{error:?}")] {
            for leak in ["secret", "pw", "deploy", "example.test", "github.com", "remotes/origin"] {
                assert!(!text.contains(leak), "{text}");
            }
        }
    }
}

#[test]
fn an_untrusted_registry_shows_only_its_scheme_and_host() {
    let shown = |raw: &str| {
        ShownRegistry::of(&canonical_registry_binding("test", raw).expect("an accepted registry URL")).to_string()
    };
    assert_eq!(shown("https://Registry.Example.com"), "`https://registry.example.com`");
    assert_eq!(
        shown("https://registry.example.com/private/team-path"),
        "`https://registry.example.com`"
    );
    // A spelling the binding check accepts but a plain URL parse would read differently never panics.
    if let Ok(binding) = canonical_registry_binding("test", "sparse+https:registry.example.com") {
        assert!(ShownRegistry::of(&binding).to_string().starts_with('`'));
    }
    // Credentials, a query and a fragment never reach this type: the binding check refuses them first.
    for secret in [
        "https://u:pw@r.example.test/",
        "https://r.example.test/?token=pw",
        "https://r.example.test/#pw",
    ] {
        assert!(canonical_registry_binding("corp", secret).is_err(), "{secret}");
    }
}

#[test]
fn a_refused_origin_says_why_in_fixed_words() {
    for (raw, reason) in [
        ("https://token@github.com/o/r.git", "HTTPS userinfo is forbidden"),
        ("http://github.com/o/r.git", "URL scheme must be HTTPS or SSH"),
        ("remotes/origin.git", "URL has no scheme"),
    ] {
        let error = origin_of(raw).optional().unwrap_err();
        assert!(error.to_string().contains(reason), "{raw}: {error}");
    }
}

#[test]
fn recheck_reports_a_unreadable_remote_as_itself_and_a_moved_remote_as_stale() {
    let runner = callisto_fixtures::git::GitRunner;
    let dir = repository_with_origin("https://github.com/example/release-fixture.git");
    let expected = prepared_git_remote(dir.path(), &runner).unwrap();
    recheck_git_remote(dir.path(), &runner, &expected).unwrap();
    callisto_fixtures::git::run_git(
        dir.path(),
        &[
            "config",
            "url.https://github.com/example/other.git.insteadOf",
            "https://github.com/example/release-fixture.git",
        ],
    );
    assert!(matches!(
        recheck_git_remote(dir.path(), &runner, &expected),
        Err(GraphError::ReleaseIntentStale { .. })
    ));
    callisto_fixtures::git::run_git(dir.path(), &["remote", "remove", "origin"]);
    assert!(matches!(
        recheck_git_remote(dir.path(), &runner, &expected),
        Err(GraphError::UnsafeGitRemote { .. })
    ));
}

/// The push URL is kept exactly as Git resolves it; only the forge identity is normalized.
#[test]
fn git_remote_binding_keeps_the_exact_ssh_url_and_rejects_credentialed_https() {
    let runner = callisto_fixtures::git::GitRunner;
    let dir = repository_with_origin("git@GitHub.com:Example/release-fixture");
    let ssh = prepared_git_remote(dir.path(), &runner).unwrap();
    assert_eq!(ssh.destinations(), ["git@GitHub.com:Example/release-fixture"]);
    assert_eq!(
        ssh.github_repository.as_ref().map(GitHubRepository::as_slug),
        Some("example/release-fixture".to_string())
    );
    let dir = repository_with_origin("https://token@github.com/example/release-fixture.git");
    assert!(prepared_git_remote(dir.path(), &runner).is_err());
}

#[test]
fn a_target_binds_its_own_configured_registry_key() {
    let (dir, runner) = super::super::tests::fixture();
    std::fs::write(
        dir.path().join("callisto.toml"),
        "[registries.crates-io]\nkind = \"cargo\"\nconfirm-timeout = \"3m\"\n\n[[package]]\nmatch = \"cargo/release-fixture\"\npublish-to = [\"crates-io\"]\n",
    )
    .unwrap();
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let workspace = Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let package = PackageId::parse("release-fixture").unwrap();
    let binding = prepared_registry_binding(&workspace, &PublishTarget::CratesIo, &package).unwrap();
    assert_eq!(binding.key.as_str(), "crates-io");
    assert_eq!(binding.endpoint, None);
    assert_eq!(binding.confirm_timeout, Some(std::time::Duration::from_secs(180)));
}

/// A cargo registry has no endpoint override: cargo takes its destination from `.cargo/config.toml`, so a `url`
/// that nothing would route to is an error, not a silent pin.
#[test]
fn a_cargo_registry_url_is_rejected_not_ignored() {
    let (dir, runner) = super::super::tests::fixture();
    std::fs::write(
        dir.path().join("callisto.toml"),
        "[registries.crates-io]\nkind = \"cargo\"\nurl = \"https://registry.example.test/index\"\n",
    )
    .unwrap();
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let error = Workspace::load(dir.path().to_path_buf(), &locator, &runner)
        .err()
        .expect("a cargo registry url must be rejected");
    assert!(
        matches!(&error, GraphError::Config(crate::error::ConfigError::CargoRegistryUrl { registry, .. }) if registry == "crates-io"),
        "{error}"
    );
}

/// A predeclared registry with no entry binds its own default.
#[test]
fn an_unconfigured_builtin_key_binds_itself() {
    let (dir, runner) = super::super::tests::fixture();
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let workspace = Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let package = PackageId::parse("release-fixture").unwrap();
    let binding = prepared_registry_binding(&workspace, &PublishTarget::Pypi { index: None }, &package).unwrap();
    assert_eq!(binding.key.as_str(), RegistryKey::PYPI);
    assert_eq!(binding.endpoint, None);
}

fn bind_pypi(config: &str, target: &PublishTarget) -> Result<PreparedRegistryBinding, GraphError> {
    let (dir, runner) = super::super::tests::fixture();
    std::fs::write(dir.path().join("callisto.toml"), config).unwrap();
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let workspace = Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let package = PackageId::parse("release-fixture").unwrap();
    prepared_registry_binding(&workspace, target, &package)
}

const PYPI_INDEX: &str = "[registries.pypi]\nkind = \"pypi\"\nurl = \"https://index.example.test/simple\"\n";
const PYPI_SPLIT: &str = "[registries.pypi]\nkind = \"pypi\"\nurl = \"https://index.example.test/simple\"\npublish-url = \"https://upload.example.test/legacy/\"\n";

#[test]
fn a_pypi_registry_without_an_upload_route_uploads_to_its_index() {
    let binding = bind_pypi(PYPI_INDEX, &PublishTarget::Pypi { index: None }).unwrap();
    assert_eq!(binding.endpoint.as_deref(), Some("https://index.example.test/simple"));
    assert_eq!(binding.publish_endpoint, None);
    assert_eq!(binding.upload_endpoint(), binding.endpoint.as_deref());
    let digest = canonical_registry_binding("pypi", "https://index.example.test/simple")
        .unwrap()
        .digest();
    assert_eq!(binding.identity, digest, "an index-only binding keeps its digest");
}

#[test]
fn a_pypi_registry_binds_its_index_and_its_upload_route_separately() {
    let binding = bind_pypi(PYPI_SPLIT, &PublishTarget::Pypi { index: None }).unwrap();
    assert_eq!(binding.endpoint.as_deref(), Some("https://index.example.test/simple"));
    assert_eq!(binding.upload_endpoint(), Some("https://upload.example.test/legacy/"));
    let index_only = bind_pypi(PYPI_INDEX, &PublishTarget::Pypi { index: None }).unwrap();
    assert_ne!(
        binding.identity, index_only.identity,
        "the upload route is part of the binding"
    );
    let moved = PYPI_SPLIT.replace("upload.example.test", "other.example.test");
    let moved = bind_pypi(&moved, &PublishTarget::Pypi { index: None }).unwrap();
    assert_ne!(binding.identity, moved.identity);
}

#[test]
fn an_upload_route_without_an_index_leaves_reads_on_the_default() {
    let config = "[registries.pypi]\nkind = \"pypi\"\npublish-url = \"https://upload.example.test/legacy/\"\n";
    let binding = bind_pypi(config, &PublishTarget::Pypi { index: None }).unwrap();
    assert_eq!(binding.endpoint, None);
    assert_eq!(binding.upload_endpoint(), Some("https://upload.example.test/legacy/"));
}

#[test]
fn an_explicit_index_on_a_package_names_both_routes() {
    let target = PublishTarget::Pypi {
        index: Some("https://own.example.test/simple".to_owned()),
    };
    let binding = bind_pypi(PYPI_SPLIT, &target).unwrap();
    assert_eq!(binding.endpoint.as_deref(), Some("https://own.example.test/simple"));
    assert_eq!(binding.publish_endpoint, None);
    assert_eq!(binding.upload_endpoint(), Some("https://own.example.test/simple"));
}

#[test]
fn an_unsafe_upload_route_is_refused_like_an_unsafe_index() {
    for unsafe_url in [
        "http://upload.example.test/legacy/",
        "https://user:pass@upload.example.test/legacy/",
        "https://upload.example.test/legacy/?token=1",
    ] {
        let config = format!("[registries.pypi]\nkind = \"pypi\"\npublish-url = \"{unsafe_url}\"\n");
        let error = bind_pypi(&config, &PublishTarget::Pypi { index: None }).unwrap_err();
        assert!(
            matches!(error, GraphError::UnsafeRegistryBinding { .. }),
            "{unsafe_url}: {error:?}"
        );
    }
}

fn npm_workspace(registries: &str) -> (tempfile::TempDir, super::super::tests::RealGitRunner) {
    let (dir, runner) = super::super::tests::fixture();
    std::fs::write(dir.path().join("callisto.toml"), registries).unwrap();
    (dir, runner)
}

fn npm_binding(registries: &str, url: &str) -> Result<PreparedRegistryBinding, GraphError> {
    let (dir, runner) = npm_workspace(registries);
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let workspace = Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let target = PublishTarget::Npm {
        registry: Some(url.to_owned()),
        access: None,
    };
    prepared_registry_binding(&workspace, &target, &PackageId::parse("lib").unwrap())
}

const CORP: &str = "[registries.corp]\nkind = \"npm\"\nurl = \"https://npm.corp.example/\"\n";

/// Only an npm override matching a configured npm registry is trusted.
#[test]
fn npm_override_must_match_a_configured_npm_registry() {
    assert!(npm_binding(CORP, "https://npm.corp.example/").is_ok());
    for untrusted in ["https://npm.evil.example/", "https://npm.corp.example/other/token-abc/"] {
        let error = npm_binding(CORP, untrusted).err();
        assert!(
            matches!(error, Some(GraphError::UntrustedNpmRegistry { .. })),
            "{untrusted}"
        );
        let message = error.expect("checked above").to_string();
        // A path can carry a token, so only scheme and host show; the text still says what must match.
        assert!(
            !message.contains("token-abc") && !message.contains("/other"),
            "{message}"
        );
        assert!(
            message.contains("publishConfig.registry")
                && message.contains("package.json")
                && message.contains("is not one of the approved `[registries]` entries")
                && message.contains("only the scheme and host are shown, compare the full URL in package.json"),
            "{message}"
        );
    }
    let cargo_kind = "[registries.corp]\nkind = \"cargo\"\n";
    assert!(matches!(
        npm_binding(cargo_kind, "https://npm.corp.example/"),
        Err(GraphError::UntrustedNpmRegistry { .. })
    ));
}

/// The scheme check runs first, so a cleartext approved host is unsafe, not untrusted.
#[test]
fn non_https_npm_override_is_unsafe_before_host_matching() {
    assert!(matches!(
        npm_binding(CORP, "http://npm.corp.example/"),
        Err(GraphError::UnsafeRegistryBinding { .. })
    ));
}

/// A crate with `publish = ["my-reg"]` binds `my-reg` when `[registries.my-reg]` is `kind = "cargo"`, and fails with
/// E330 when `[registries.my-reg]` is missing or declared for another ecosystem.
#[test]
fn cargo_manifest_named_registry_requires_configured_cargo_registry() {
    let (dir, runner) = super::super::tests::fixture();
    let manifest = dir.path().join("Cargo.toml");
    let body = std::fs::read_to_string(&manifest).unwrap();
    let updated = body.replacen("[package]\n", "[package]\npublish = [\"my-reg\"]\n", 1);
    assert_ne!(updated, body, "fixture Cargo.toml must have a [package] header");
    std::fs::write(&manifest, updated).unwrap();
    let package = PackageId::parse("release-fixture").unwrap();
    let target = PublishTarget::CargoRegistry {
        name: RegistryKey("my-reg".to_owned()),
    };

    // Unconfigured: fails with E330 naming Cargo.toml and package.publish.
    std::fs::write(dir.path().join("callisto.toml"), "").unwrap();
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let workspace = Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let loaded = workspace.graph.packages().find(|pkg| pkg.id == package).unwrap();
    assert_eq!(loaded.publish_to, vec![target.clone()]);
    let missing = prepared_registry_binding(&workspace, &target, &package).unwrap_err();
    assert!(
        matches!(
            &missing,
            GraphError::Config(crate::error::ConfigError::InvalidPublishTarget { location, value, .. })
                if location == "package.publish" && value == "my-reg"
        ),
        "{missing:?}"
    );

    // Wrong ecosystem kind: still fails with E330.
    std::fs::write(
        dir.path().join("callisto.toml"),
        "[registries.my-reg]\nkind = \"npm\"\nurl = \"https://npm.example/\"\n",
    )
    .unwrap();
    let workspace = Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let wrong_kind = prepared_registry_binding(&workspace, &target, &package).unwrap_err();
    assert!(
        matches!(
            &wrong_kind,
            GraphError::Config(crate::error::ConfigError::InvalidPublishTarget { location, value, .. })
                if location == "package.publish" && value == "my-reg"
        ),
        "{wrong_kind:?}"
    );

    // Declared as `kind = "cargo"`: binds cleanly.
    std::fs::write(
        dir.path().join("callisto.toml"),
        "[registries.my-reg]\nkind = \"cargo\"\n",
    )
    .unwrap();
    let workspace = Workspace::load(dir.path().to_path_buf(), &locator, &runner).unwrap();
    let binding = prepared_registry_binding(&workspace, &target, &package).unwrap();
    assert_eq!(binding.key.as_str(), "my-reg");
    assert_eq!(binding.endpoint, None);
}
