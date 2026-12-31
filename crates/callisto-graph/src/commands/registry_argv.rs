//! Pure argv construction for "publish a package to its registry", plus
//! subprocess-output classification for the same three ecosystems (Cargo,
//! npm, PyPI).
//!
//! This module owns exactly two questions per ecosystem: *what command do we
//! run* (given package/plan facts and already-detected environment facts --
//! never a [`callisto_model::CommandRunner`] call of its own) and *what did
//! the finished command's output mean*. Actually invoking the command, and
//! any retry/backoff policy around a failed attempt, is the caller's job --
//! see the durable release executor's single production publish path.
//!
//! A small amount of local filesystem reading happens here (the Cargo
//! on-disk version check, npm package-manager detection from lockfiles, the
//! PyPI interpreter's PATH lookup) -- that's "gathering the facts needed to
//! build the right argv", not executing a publish. It never shells out.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use callisto_manifests::WorkspaceCargoResolver;
use callisto_model::{CommandOutput, Ecosystem, NpmAccess, PackageId, PublishOutcome, RegistryError, Version};

use crate::error::{GraphError, ReleasePreconditionRequirement};

/// Default fallback wait (seconds) when a registry does not supply a
/// `retry_after` value and the classifier cannot parse one from output.
const DEFAULT_RATE_LIMIT_WAIT_SECS: u64 = 60;

/// One subprocess invocation: program, args, and working directory. Building
/// this is the entire job of the `*_publish_argv` functions below --
/// executing it is the caller's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argv {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

// ---------------------------------------------------------------- cargo

/// Whether `cargo publish` compiles the packaged crate before uploading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CargoVerification {
    /// Cargo's own verification build, for a run with no credential-free job before it.
    Build,
    /// A credential-free job already ran `cargo package` over the release's crates, so the credentialed job compiles nothing.
    PackagedElsewhere,
}

/// Builds the exact `cargo publish` argv for one crate: `--manifest-path`
/// (so the caller can keep the workspace root as its own working directory)
/// plus `--locked`, so a stale `Cargo.lock` fails the publish immediately
/// instead of `cargo` silently re-resolving one at publish time.
/// `registry_key` is `Some` only for a non-default registry -- crates.io is
/// the implicit default and never needs `--registry`.
///
/// Before returning, verifies that the on-disk `Cargo.toml` version under
/// `package_dir` (resolving `version.workspace = true` against the
/// workspace root's `[workspace.package].version` when present) matches
/// `version` -- this is the one behavior `SubprocessRegistryClient` had that
/// the durable release executor's own `dispatch_registry` had silently
/// dropped: it catches the common mistake of running `release execute`
/// without first running `callisto version`, which would otherwise silently
/// publish the old on-disk version.
pub fn cargo_publish_argv(
    workspace_root: &Path,
    package_dir: &Path,
    package_name: &str,
    version: &Version,
    registry_key: Option<&str>,
    verification: CargoVerification,
) -> Result<Argv, GraphError> {
    verify_cargo_ondisk_version(workspace_root, package_dir, package_name, version)?;

    let manifest_path = workspace_root.join(package_dir).join("Cargo.toml");
    let mut args = vec![
        "publish".to_string(),
        "--manifest-path".to_string(),
        manifest_path.to_string_lossy().into_owned(),
        "--locked".to_string(),
    ];
    if verification == CargoVerification::PackagedElsewhere {
        args.push("--no-verify".to_string());
    }
    if let Some(reg) = registry_key {
        args.push("--registry".to_string());
        args.push(reg.to_string());
    }
    Ok(Argv {
        program: "cargo".to_string(),
        args,
        cwd: cargo_workspace_dir(workspace_root, package_dir)?,
    })
}

/// The directory of the Cargo workspace the package at `package_dir` belongs to. Cargo reads `.cargo/config.toml`
/// (registries, credentials) from where it runs, so a command about the package runs here, not at the workspace root.
pub(crate) fn cargo_workspace_dir(workspace_root: &Path, package_dir: &Path) -> Result<PathBuf, GraphError> {
    let root_manifest = callisto_manifests::cargo_workspace_of(
        &mut callisto_manifests::WorkspaceReads::default(),
        workspace_root,
        &package_dir.join("Cargo.toml"),
    )?;
    Ok(workspace_root.join(root_manifest.parent().unwrap_or(Path::new(""))))
}

fn verify_cargo_ondisk_version(
    workspace_root: &Path,
    package_dir: &Path,
    package_name: &str,
    planned: &Version,
) -> Result<(), GraphError> {
    let manifest_path = workspace_root.join(package_dir).join("Cargo.toml");
    let contents = std::fs::read_to_string(&manifest_path).map_err(|error| GraphError::ReleaseInputRead {
        path: manifest_path.clone(),
        message: error.to_string(),
    })?;
    let contents = callisto_model::strict_fs::strip_bom(&contents);
    // Read `version` via `toml::Value`: `version.workspace = true` makes it a table, not a string.
    let parsed = toml::from_str::<toml::Value>(contents).map_err(|error| GraphError::ReleaseInputRead {
        path: manifest_path.clone(),
        message: error.to_string(),
    })?;
    let version_value =
        parsed
            .get("package")
            .and_then(|p| p.get("version"))
            .ok_or_else(|| GraphError::ReleaseInputRead {
                path: manifest_path.clone(),
                message: "missing [package].version".to_string(),
            })?;

    let on_disk = if let Some(s) = version_value.as_str() {
        s.to_string()
    } else if version_value.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
        let member = package_dir.join("Cargo.toml");
        let document = callisto_manifests::parse_manifest(&member, contents)?;
        let root_manifest = callisto_manifests::enclosing_workspace_manifest(workspace_root, &member, &document)?
            .ok_or_else(|| GraphError::ReleaseInputRead {
                path: manifest_path.clone(),
                message: "`version.workspace = true` but no Cargo workspace governs it".to_string(),
            })?;
        let root_manifest_path = workspace_root.join(&root_manifest);
        let resolver = WorkspaceCargoResolver::load_at(workspace_root, &root_manifest)?;
        let ws_version = resolver
            .workspace_version()?
            .ok_or_else(|| GraphError::ReleaseInputRead {
                path: root_manifest_path.clone(),
                message: "`version.workspace = true` but the workspace root has no [workspace.package].version"
                    .to_string(),
            })?;
        ws_version.render().to_string()
    } else {
        return Err(GraphError::ReleaseInputRead {
            path: manifest_path,
            message: "[package].version is neither a string nor a `{ workspace = true }` table".to_string(),
        });
    };

    let found = Version::parse(&on_disk, planned.grammar())?;
    if found != *planned {
        let package =
            PackageId::prefixed(Ecosystem::Cargo, package_name).map_err(|error| GraphError::ReleaseInputRead {
                path: manifest_path,
                message: format!("invalid Cargo package name `{package_name}`: {error}"),
            })?;
        return Err(GraphError::OnDiskVersionDrift {
            package,
            expected: planned.clone(),
            found,
        });
    }
    Ok(())
}

/// `cargo fetch --locked` for one Cargo workspace: downloads dependencies, which may need registry tokens, without
/// running any project code.
pub fn cargo_fetch_argv(workspace_dir: &Path) -> Argv {
    Argv {
        program: "cargo".to_string(),
        args: vec!["fetch".to_string(), "--locked".to_string()],
        cwd: workspace_dir.to_path_buf(),
    }
}

/// `cargo package --locked --offline -p <crate>...` for the crates of one Cargo workspace, run from that workspace's
/// directory after [`cargo_fetch_argv`]. One call for the whole set: a crate cannot resolve an unpublished sibling of
/// the same release on its own.
pub fn cargo_package_argv(workspace_dir: &Path, crates: &[String]) -> Argv {
    cargo_package_argv_with_mode(workspace_dir, crates, true)
}

/// `cargo package --locked --no-verify` of one crate into `target`, for comparing its bytes; nothing is compiled.
pub(crate) fn cargo_package_one_argv(cwd: PathBuf, package_dir: &Path, target: &Path) -> Argv {
    let path = |path: &Path| path.to_string_lossy().into_owned();
    Argv {
        program: "cargo".to_owned(),
        args: vec![
            "package".to_owned(),
            "--locked".to_owned(),
            "--no-verify".to_owned(),
            "--manifest-path".to_owned(),
            path(&package_dir.join("Cargo.toml")),
            "--target-dir".to_owned(),
            path(target),
        ],
        cwd,
    }
}

/// `cargo package --locked -p <crate>...` (without `--offline`), used as a token-free fallback when an independent-versioning
/// workspace packages a crate that depends on an already-published `{ path, version }` sibling not cached by workspace `cargo fetch`.
pub fn cargo_package_online_argv(workspace_dir: &Path, crates: &[String]) -> Argv {
    cargo_package_argv_with_mode(workspace_dir, crates, false)
}

fn cargo_package_argv_with_mode(workspace_dir: &Path, crates: &[String], offline: bool) -> Argv {
    let mut args = vec!["package".to_string(), "--locked".to_string()];
    if offline {
        args.push("--offline".to_string());
    }
    for name in crates {
        args.push("-p".to_string());
        args.push(name.clone());
    }
    Argv {
        program: "cargo".to_string(),
        args,
        cwd: workspace_dir.to_path_buf(),
    }
}

// ------------------------------------------------------------------ npm

/// The npm-compatible package manager a workspace uses, detected from
/// lockfile presence. Each one packs with its own command -- see
/// [`npm_pack_argv`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpmPackageManager {
    Pnpm,
    Yarn,
    Bun,
    Npm,
}

impl NpmPackageManager {
    /// The executable, which is also the name `packageManager` uses.
    pub fn program(self) -> &'static str {
        match self {
            Self::Pnpm => "pnpm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
            Self::Npm => "npm",
        }
    }
}

/// Detects the npm-compatible package manager of the workspace in `workspace_dir` from the files that mark it.
/// Detection priority: pnpm > yarn > bun > npm (default). A `pnpm-workspace.yaml` is pnpm even where the lockfile is not
/// committed, and a file that cannot be inspected is an error, not a reason to fall back to `npm`.
///
/// The package manager comes from the workspace, so a pnpm or yarn workspace packs with its own tool, not
/// plain `npm pack`.
///
/// # Errors
///
/// A marker file cannot be inspected.
pub fn detect_npm_package_manager(workspace_dir: &Path) -> Result<NpmPackageManager, GraphError> {
    let present = |name: &str| -> Result<bool, GraphError> {
        let path = workspace_dir.join(name);
        callisto_model::strict_fs::exists(&path).map_err(|error| GraphError::ReleaseInputRead {
            path,
            message: error.to_string(),
        })
    };
    Ok(
        if present("pnpm-lock.yaml")? || present(crate::workspace_owner::PNPM_WORKSPACE_MANIFEST)? {
            NpmPackageManager::Pnpm
        } else if present("yarn.lock")? {
            NpmPackageManager::Yarn
        } else if present("bun.lockb")? || present("bun.lock")? {
            // bun.lockb is the legacy binary lockfile format; bun.lock (text) is
            // written by Bun >= 1.1.1. Both signal a bun-managed workspace.
            NpmPackageManager::Bun
        } else {
            NpmPackageManager::Npm
        },
    )
}

/// Refuses a registry set where only yarn or bun reads it. The publish is `npm publish <tarball>`, which ignores
/// `.yarnrc.yml` and `bunfig.toml`, so the tarball would go to a registry the project did not choose.
///
/// # Errors
///
/// The workspace that owns `package_dir` uses yarn and its `.yarnrc.yml` sets `npmPublishRegistry` or
/// `npmRegistryServer` (at the top level or under `npmScopes`), or uses bun and its `bunfig.toml` sets a registry; or
/// one of those files cannot be read.
pub(crate) fn require_registry_npm_publish_honors(workspace_root: &Path, package_dir: &Path) -> Result<(), GraphError> {
    let workspace = workspace_root.join(crate::workspace_owner::npm_workspace_dir(workspace_root, package_dir)?);
    let unsupported = |file: &'static str, key: String| GraphError::UnsupportedRelease {
        feature: crate::error::UnsupportedReleaseFeature::NpmRegistryConfig { file, key },
    };
    let read = |file: &str| -> Result<Option<String>, GraphError> {
        let path = workspace.join(file);
        if !callisto_model::strict_fs::exists(&path).map_err(|error| GraphError::ReleaseInputRead {
            path: path.clone(),
            message: error.to_string(),
        })? {
            return Ok(None);
        }
        std::fs::read_to_string(&path)
            .map(Some)
            .map_err(|error| GraphError::ReleaseInputRead {
                path,
                message: error.to_string(),
            })
    };
    match detect_npm_package_manager(&workspace)? {
        NpmPackageManager::Yarn => {
            let Some(text) = read(".yarnrc.yml")? else {
                return Ok(());
            };
            let docs = yaml_rust2::YamlLoader::load_from_str(callisto_model::strict_fs::strip_bom(&text)).map_err(
                |error| GraphError::ReleaseInputRead {
                    path: workspace.join(".yarnrc.yml"),
                    message: error.to_string(),
                },
            )?;
            let Some(config) = docs.first() else {
                return Ok(());
            };
            const KEYS: [&str; 2] = ["npmPublishRegistry", "npmRegistryServer"];
            for key in KEYS {
                if !config[key].is_badvalue() {
                    return Err(unsupported(".yarnrc.yml", key.to_owned()));
                }
            }
            if let Some(scopes) = config["npmScopes"].as_hash() {
                for (scope, settings) in scopes {
                    for key in KEYS {
                        if !settings[key].is_badvalue() {
                            let scope = scope.as_str().unwrap_or_default();
                            return Err(unsupported(".yarnrc.yml", format!("npmScopes.{scope}.{key}")));
                        }
                    }
                }
            }
        }
        NpmPackageManager::Bun => {
            let Some(text) = read("bunfig.toml")? else {
                return Ok(());
            };
            let config: toml::Table = toml::from_str(callisto_model::strict_fs::strip_bom(&text)).map_err(|error| {
                GraphError::ReleaseInputRead {
                    path: workspace.join("bunfig.toml"),
                    message: error.to_string(),
                }
            })?;
            let install = config.get("install").and_then(toml::Value::as_table);
            if install.is_some_and(|install| install.contains_key("registry")) {
                return Err(unsupported("bunfig.toml", "install.registry".to_owned()));
            }
            if let Some(scope) = install
                .and_then(|install| install.get("scopes"))
                .and_then(toml::Value::as_table)
                .and_then(|scopes| scopes.keys().next())
            {
                return Err(unsupported("bunfig.toml", format!("install.scopes.{scope}")));
            }
        }
        NpmPackageManager::Pnpm | NpmPackageManager::Npm => {}
    }
    Ok(())
}

/// Packs the package in `package_dir` into the empty directory `destination` with the tool that owns its workspace, so
/// `workspace:` and `catalog:` ranges are rewritten into the tarball. Both paths are absolute and the tool runs in
/// `package_dir`. The package's `prepack` and `prepare` scripts run here, so this runs without credentials.
///
/// | Package manager | Program | Args                                  |
/// |------------------|---------|---------------------------------------|
/// | Pnpm             | `pnpm`  | `pack --pack-destination <dir>`       |
/// | Yarn             | `yarn`  | `pack --out <dir>/package.tgz`          |
/// | Bun              | `bun`   | `pm pack --destination <dir>`         |
/// | Npm              | `npm`   | `pack --pack-destination <dir>`       |
pub fn npm_pack_argv(package_dir: &Path, package_manager: NpmPackageManager, destination: &Path) -> Argv {
    let destination = destination.to_string_lossy().into_owned();
    let (program, args) = match package_manager {
        NpmPackageManager::Pnpm => (
            "pnpm",
            vec!["pack".to_string(), "--pack-destination".to_string(), destination],
        ),
        NpmPackageManager::Yarn => (
            "yarn",
            vec![
                "pack".to_string(),
                "--out".to_string(),
                format!("{destination}/package.tgz"),
            ],
        ),
        NpmPackageManager::Bun => (
            "bun",
            vec![
                "pm".to_string(),
                "pack".to_string(),
                "--destination".to_string(),
                destination,
            ],
        ),
        NpmPackageManager::Npm => (
            "npm",
            vec!["pack".to_string(), "--pack-destination".to_string(), destination],
        ),
    };
    Argv {
        program: program.to_string(),
        args,
        cwd: package_dir.to_path_buf(),
    }
}

/// Publishes the sealed `tarball` with `npm`, from `workspace_dir` (the workspace that owns the package, where its
/// `.npmrc` is read), whatever tool packed it. `--ignore-scripts` keeps the package's lifecycle scripts out of the job
/// that holds the registry credentials. The tarball path is absolute, so it cannot be read as an option.
pub fn npm_publish_tarball_argv(
    workspace_dir: &Path,
    tarball: &Path,
    package_name: &str,
    tag: Option<&str>,
    access: Option<NpmAccess>,
    registry: Option<&str>,
) -> Argv {
    let mut args = vec![
        "publish".to_string(),
        tarball.to_string_lossy().into_owned(),
        "--ignore-scripts".to_string(),
    ];
    args.extend(npm_publish_flags(package_name, tag, access, registry));
    Argv {
        program: "npm".to_string(),
        args,
        cwd: workspace_dir.to_path_buf(),
    }
}

/// The access an npm package publishes with: the explicit `publishConfig.access`,
/// else `public` for a scoped `@scope/name` (npm defaults scoped packages to restricted).
pub fn npm_default_access(name: &str, explicit: Option<NpmAccess>) -> Option<NpmAccess> {
    explicit.or_else(|| name.starts_with('@').then_some(NpmAccess::Public))
}

/// `--tag`/`--access`/`--registry` of an npm publish.
fn npm_publish_flags(
    package_name: &str,
    tag: Option<&str>,
    access: Option<NpmAccess>,
    registry: Option<&str>,
) -> Vec<String> {
    let mut extra: Vec<String> = Vec::new();
    if let Some(t) = tag {
        extra.push("--tag".to_string());
        extra.push(t.to_string());
    }
    if let Some(access) = npm_default_access(package_name, access) {
        extra.push("--access".to_string());
        extra.push(
            match access {
                NpmAccess::Public => "public",
                NpmAccess::Restricted => "restricted",
            }
            .to_string(),
        );
    }
    if let Some(reg) = registry {
        extra.push("--registry".to_string());
        extra.push(reg.to_string());
    }
    extra
}

// ----------------------------------------------------------------- pypi

/// `python -m build --sdist --wheel --outdir <outdir>` in `source_dir`, with the first interpreter on PATH and
/// `SOURCE_DATE_EPOCH` set so backends that honor it stamp the same time into every rebuild.
pub fn pypi_build_argv(source_dir: &Path, outdir: &Path, source_date_epoch: u64) -> Result<Argv, GraphError> {
    let interpreter = resolve_python_interpreter(std::env::var_os("PATH").as_deref())?;
    Ok(Argv {
        program: "env".to_string(),
        args: vec![
            format!("SOURCE_DATE_EPOCH={source_date_epoch}"),
            interpreter.to_string(),
            "-m".to_string(),
            "build".to_string(),
            "--sdist".to_string(),
            "--wheel".to_string(),
            "--outdir".to_string(),
            outdir.to_string_lossy().into_owned(),
        ],
        cwd: source_dir.to_path_buf(),
    })
}

/// `uv publish` of exactly `files`, never a glob or `--check-url`; `--no-config` keeps a project's `[tool.uv]` from
/// changing the destination.
pub fn pypi_upload_argv(workspace_root: &Path, package_dir: &Path, index: Option<&str>, files: &[PathBuf]) -> Argv {
    let mut args = vec!["publish".to_string(), "--no-config".to_string()];
    if let Some(index) = index {
        args.push("--publish-url".to_string());
        args.push(index.to_string());
    }
    args.extend(files.iter().map(|file| file.to_string_lossy().into_owned()));
    Argv {
        program: "uv".to_string(),
        args,
        cwd: workspace_root.join(package_dir),
    }
}

/// Resolves the interpreter for the PyPI build step's `python -m build`:
/// prefers `python3` -- the only name macOS and Debian systems guarantee --
/// and falls back to bare `python` for systems that only ship that. Errors
/// naming both when neither is on `path_value`.
///
/// `path_value` is injected rather than read from `$PATH` directly so tests
/// can exercise both resolutions and the error without mutating process-wide
/// environment state.
fn resolve_python_interpreter(path_value: Option<&OsStr>) -> Result<&'static str, GraphError> {
    if exists_on_path("python3", path_value) {
        Ok("python3")
    } else if exists_on_path("python", path_value) {
        Ok("python")
    } else {
        Err(GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::PythonInterpreterOnPath,
        })
    }
}

/// Whether `program` exists as a file in some directory of `path_value` --
/// PATH-lookup semantics, without ever spawning it.
fn exists_on_path(program: &str, path_value: Option<&OsStr>) -> bool {
    path_value.is_some_and(|path| std::env::split_paths(path).any(|dir| dir.join(program).is_file()))
}

// ---- shared output-classification helpers --------------------------------

fn combined_lower(output: &CommandOutput) -> String {
    format!("{}\n{}", output.stdout, output.stderr).to_lowercase()
}

/// Parses a numeric retry-after value (seconds) as reported by a registry
/// tool's output.
fn parse_retry_after(raw: &str) -> Option<Duration> {
    raw.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// Looks for a `retry after <N>` mention in already-lowercased text and
/// parses `<N>` as a whole-second duration.
fn extract_retry_after_duration(text_lower: &str) -> Option<Duration> {
    const NEEDLE: &str = "retry after ";
    let idx = text_lower.find(NEEDLE)?;
    let rest = &text_lower[idx + NEEDLE.len()..];
    let token = rest.split_whitespace().next()?;
    let digits: String = token.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    parse_retry_after(&digits)
}

fn detect_rate_limit(text_lower: &str) -> Option<RegistryError> {
    // Match rate-limit text with context; a bare "429" appears in cargo's size output ("429.1KiB").
    let is_rate_limited = text_lower.contains("too many requests")
        || text_lower.contains("rate limit")
        || text_lower.contains("erate_limit")
        || (text_lower.contains("429")
            && (text_lower.contains("too many") || text_lower.contains("rate") || text_lower.contains("retry")));
    if is_rate_limited {
        let dur = extract_retry_after_duration(text_lower).unwrap_or(Duration::from_secs(DEFAULT_RATE_LIMIT_WAIT_SECS));
        Some(RegistryError::RateLimited(dur))
    } else {
        None
    }
}

fn detect_auth_failure(text_lower: &str, output: &CommandOutput) -> Option<RegistryError> {
    // Match 401/403 with context, like the 429 guard; byte counts and timings contain those digits.
    if (text_lower.contains("401") && text_lower.contains("auth"))
        || (text_lower.contains("403") && (text_lower.contains("auth") || text_lower.contains("forbidden")))
        || text_lower.contains("authentication")
        || text_lower.contains("not logged in")
        || text_lower.contains("invalid token")
        || text_lower.contains("forbidden")
    {
        Some(RegistryError::AuthFailed(output.failure_summary()))
    } else {
        None
    }
}

/// Classifies combined `cargo publish` output into a [`PublishOutcome`] or
/// [`RegistryError`].
pub(crate) fn classify_cargo_output(output: &CommandOutput) -> Result<PublishOutcome, RegistryError> {
    let combined = combined_lower(output);

    // Success first: only a failed publish can mean the version is already there, and a successful one may print
    // anything, including those words.
    if output.success() {
        return Ok(PublishOutcome::Published);
    }
    if combined.contains("already exists") || combined.contains("already uploaded") {
        return Ok(PublishOutcome::AlreadyPublished);
    }
    if let Some(err) = detect_rate_limit(&combined) {
        return Err(err);
    }
    if let Some(err) = detect_auth_failure(&combined, output) {
        return Err(err);
    }
    Err(RegistryError::Other(format!(
        "cargo publish failed: {}",
        output.failure_summary()
    )))
}

/// Classifies combined `npm publish` (or `pnpm`/`yarn`/`bun` equivalent)
/// output into a [`PublishOutcome`] or [`RegistryError`].
pub(crate) fn classify_npm_publish_output(output: &CommandOutput) -> Result<PublishOutcome, RegistryError> {
    let combined = combined_lower(output);

    // Success first, as for cargo. On failure only npm's own conflict signals count: a bare `e409` can sit in a bundle
    // name or hash.
    if output.success() {
        return Ok(PublishOutcome::Published);
    }
    if combined.contains("code e409")
        || combined.contains("code epublishconflict")
        || combined.contains("cannot publish over the previously published versions")
    {
        return Ok(PublishOutcome::AlreadyPublished);
    }
    if let Some(err) = detect_rate_limit(&combined) {
        return Err(err);
    }
    if let Some(err) = detect_auth_failure(&combined, output) {
        return Err(err);
    }
    Err(RegistryError::Other(format!(
        "npm publish failed: {}",
        output.failure_summary()
    )))
}

/// Classifies combined `uv publish` output into a [`PublishOutcome`] or [`RegistryError`].
///
/// Without `--check-url` uv never skips a file: one the server refuses as already there (pypiserver's `409 Conflict`)
/// fails the run and is never [`PublishOutcome::AlreadyPublished`]; confirmation checks the index's bytes either way.
pub(crate) fn classify_uv_publish_output(output: &CommandOutput) -> Result<PublishOutcome, RegistryError> {
    if output.success() {
        return Ok(PublishOutcome::Published);
    }
    let combined = combined_lower(output);
    if let Some(err) = detect_rate_limit(&combined) {
        return Err(err);
    }
    if let Some(err) = detect_auth_failure(&combined, output) {
        return Err(err);
    }
    if combined.contains("missing credentials") {
        return Err(RegistryError::AuthFailed(output.failure_summary()));
    }
    Err(RegistryError::Other(format!(
        "uv publish failed: {}",
        output.failure_summary()
    )))
}

#[cfg(test)]
mod tests;
