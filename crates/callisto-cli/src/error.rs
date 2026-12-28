use callisto_graph::locate::LocateError;
use callisto_graph::{ConfigError, ExitKind, GraphError, HOSTED_ORIGIN_FORMS};
use callisto_model::CommandError;
use miette::Diagnostic;

/// Formats a [`CliError`] as a JSON value with a consistent error envelope:
///
/// ```json
/// {
///   "schemaVersion": 1,
///   "command": "add",
///   "dryRun": false,
///   "error": {
///     "code": "E211",
///     "message": "human-readable error text",
///     "help": "optional guidance string or null",
///     "path": "optional filesystem path or null"
///   }
/// }
/// ```
///
/// `command` is the one the command's success report carries, with the subcommand for `release plan`,
/// `release-pr verify` and the like (see [`crate::cli::Command::report_name`]), and `dryRun` is `--dry-run`.
/// Both come from the parsed arguments, not derived from the error itself --
/// an error can occur before enough context exists to reconstruct it any
/// other way (e.g. an argument-parsing failure).
///
/// `"code"`, `"message"`, `"help"`, and `"path"` are always present;
/// `"help"`/`"path"` are `null` when the diagnostic provides none. This
/// guarantees a stable shape regardless of which [`CliError`] variant is
/// serialized.
pub fn format_error_json(command: &str, dry_run: bool, err: &CliError) -> serde_json::Value {
    let code = err.code().map(|c| c.to_string()).unwrap_or_else(|| "E000".to_string());
    let help = err.help().map(|h| h.to_string());
    let path = err.path().map(|p| p.display().to_string());
    serde_json::json!({
        "schemaVersion": callisto_model::SCHEMA_VERSION,
        "command": command,
        "dryRun": dry_run,
        "error": {
            "code": code,
            "message": err.to_string(),
            "help": help,
            "path": path,
        }
    })
}

impl From<inquire::InquireError> for CliError {
    fn from(error: inquire::InquireError) -> Self {
        match error {
            inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted => Self::Cancelled,
            other => Self::Interactive(other),
        }
    }
}

impl CliError {
    pub fn exit_kind(&self) -> ExitKind {
        match self {
            Self::Graph(error) => error.exit_kind(),
            Self::Config(error) => error.exit_kind(),
            Self::NotATty { .. }
            | Self::ReleasePendingFromInvalid { .. }
            | Self::DryRunRefused { .. }
            | Self::ReleaseCommitInvalid { .. }
            | Self::ReleaseDecisionOutsideSource { .. }
            | Self::ReleaseDecisionPathInvalid { .. }
            | Self::ReleasePackageInvalid { .. }
            | Self::ReleaseOrchestrationRevisionInvalid { .. }
            | Self::ReleaseArtifactRepositoryInvalid { .. }
            | Self::ReleaseOrchestrationFlagsRequired
            | Self::ReleaseUnexpectedArtifactInputs
            | Self::ReleaseMissingArtifactInputs
            | Self::ReleasePrArgJsonInvalid { .. }
            | Self::ReleaseForgeRepositoryMismatch { from_flag: true, .. }
            | Self::InitRequiresYes { .. }
            | Self::InitMissingFlags { .. }
            | Self::InitChangesetsAccess { .. }
            | Self::InitWorkflowFlagsConflict
            | Self::InitFlagRequiresArtifactTarget { .. }
            | Self::AddInvalidPackageSpec { .. }
            | Self::InvalidSeverity { .. }
            | Self::AddSummaryRequired
            | Self::AddDuplicatePackage { .. }
            | Self::AddSummaryEmpty
            | Self::VersionEmitDryRun { .. }
            | Self::PreTagEmpty
            | Self::HelpUnknownCommand { .. } => ExitKind::Usage,
            _ => ExitKind::Runtime,
        }
    }
}

#[derive(Debug, thiserror::Error, Diagnostic)]
#[non_exhaustive]
pub enum CliError {
    #[error(transparent)]
    #[diagnostic(transparent)]
    Graph(#[from] GraphError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    Locate(#[from] LocateError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    Config(#[from] ConfigError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    Command(#[from] CommandError),

    #[error(transparent)]
    #[diagnostic(
        code(E211),
        help("verify registry credentials/authentication and network connectivity, then retry")
    )]
    Registry(#[from] callisto_model::RegistryError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    ChangesetWrite(#[from] callisto_model::format::WriteError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    Manifest(#[from] callisto_model::ManifestError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    Vcs(#[from] callisto_model::vcs::VcsError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    ReleasePrDecision(#[from] callisto_model::ReleasePrDecisionError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    ReleaseIntent(#[from] callisto_model::ReleaseIntentError),

    #[error(transparent)]
    #[diagnostic(transparent)]
    Model(#[from] callisto_model::ModelError),

    #[error("interactive prompt failed: {0}")]
    #[diagnostic(
        code(E269),
        help("pass flags explicitly to skip interactive prompts, or run in a terminal")
    )]
    Interactive(inquire::InquireError),

    /// Esc or Ctrl-C at a prompt; `main` renders it like any error and exits 130.
    #[error("{}", crate::tty::CANCELLED)]
    #[diagnostic(
        code(E343),
        help("nothing was written; run the command again, or pass flags explicitly to skip the prompts")
    )]
    Cancelled,

    #[error(transparent)]
    #[diagnostic(
        code(E212),
        help("Check that .changeset/pre.json is valid JSON and was not partially written.")
    )]
    PreJson(#[from] callisto_model::format::PreJsonError),

    #[error("I/O error{}", match &path {
        Some(p) => format!(" accessing `{}`", p.display()),
        None => String::new(),
    })]
    #[diagnostic(
        code(E213),
        help("check that the path exists and that you have permission to access it")
    )]
    Io {
        #[source]
        source: std::io::Error,
        path: Option<std::path::PathBuf>,
    },

    #[error(
        "refusing to prompt interactively: prompts need a terminal on stdin and stderr and `--format text`; missing: {}",
        missing.join(", ")
    )]
    #[diagnostic(
        code(E214),
        help("pass --package <ecosystem>/<name>:<severity> (repeatable) and --summary <text>")
    )]
    NotATty { missing: Vec<&'static str> },

    #[error("release intent `{}` declares schema version {found}, but this build reads version {expected}", path.display())]
    #[diagnostic(
        code(E215),
        help("re-run `callisto release plan` to derive a fresh intent: an intent is bound to one build's operation graph and is never reused across versions")
    )]
    ReleaseIntentSchemaUnsupported {
        path: std::path::PathBuf,
        found: String,
        expected: u8,
    },

    #[error("release intent declares no binary artifact slots; no artifact manifest can be created")]
    #[diagnostic(code(E219), help("plan the release with --orchestration-revision and --artifact-repository so the intent declares artifact slots"))]
    ReleaseNoArtifactSlots,

    #[error("release intent publishes no {ecosystem} package; there is nothing to build or seal")]
    #[diagnostic(
        code(E308),
        help("drop --seal-python and `release build-python` for an intent without a Python publish, --seal-npm and `release pack-npm` for one without an npm publish, or `release package-cargo` for one without a crate publish")
    )]
    ReleaseNoSealablePublishes { ecosystem: &'static str },

    #[error("`--from` must be a full commit SHA: {reason}")]
    #[diagnostic(
        code(E327),
        help("pass the full 40-character hexadecimal SHA, for example the `source` of an entry from `callisto release pending`")
    )]
    ReleasePendingFromInvalid { reason: String },

    #[error("{command} refuses --dry-run")]
    #[diagnostic(code(E309), help("re-run `callisto {command}` without --dry-run"))]
    DryRunRefused { command: &'static str },

    #[error("artifact manifests require a Git commit release source")]
    #[diagnostic(code(E220), help("plan the release from a Git commit source"))]
    ReleaseManifestSourceNotGit,

    #[error("artifact `{asset}` must be a regular file directly in `{dir}`")]
    #[diagnostic(
        code(E221),
        help("place the built asset as a plain file (not a symlink or directory) directly in the artifact directory")
    )]
    ReleaseArtifactNotRegularFile { asset: String, dir: String },

    #[error("artifact `{asset}` resolves outside `{dir}`")]
    #[diagnostic(
        code(E222),
        help("remove symlinks so every asset resolves inside the artifact directory")
    )]
    ReleaseArtifactEscapesDirectory { asset: String, dir: String },

    #[error("cannot create artifact manifest: {detail}")]
    #[diagnostic(
        code(E223),
        help("check that the artifact directory holds exactly the assets the intent declares")
    )]
    ReleaseManifestInvalid { detail: String },

    #[error("invalid merged release commit `{raw}`: {detail}")]
    #[diagnostic(code(E224), help("pass the full commit SHA of the merged release commit"))]
    ReleaseCommitInvalid { raw: String, detail: String },

    #[error("release decision {decision} must be inside selected source root {root}")]
    #[diagnostic(
        code(E225),
        help("point --decision at a file inside the source root selected with --source-root")
    )]
    ReleaseDecisionOutsideSource { decision: String, root: String },

    #[error("invalid release decision path {path}: {detail}")]
    #[diagnostic(code(E226), help("pass a repository-relative decision path without `..` components"))]
    ReleaseDecisionPathInvalid { path: String, detail: String },

    #[error("invalid release package `{raw}`: {detail}; use an exact ecosystem-qualified identity such as cargo/callisto-cli")]
    #[diagnostic(
        code(E227),
        help("name each package as <ecosystem>/<name>, for example cargo/callisto-cli")
    )]
    ReleasePackageInvalid { raw: String, detail: String },

    #[error("invalid orchestration revision `{revision}`: {detail}")]
    #[diagnostic(code(E228), help("pass the full commit SHA of the orchestration workflow revision"))]
    ReleaseOrchestrationRevisionInvalid { revision: String, detail: String },

    #[error("invalid artifact repository `{repository}`: {detail}")]
    #[diagnostic(code(E229), help("pass the forge repository as <owner>/<repo>"))]
    ReleaseArtifactRepositoryInvalid { repository: String, detail: String },

    #[error("[release].forge-repository is `{configured}`, but the release targets `{requested}`")]
    #[diagnostic(
        code(E230),
        help("plan with an --artifact-repository matching [release].forge-repository in callisto.toml")
    )]
    ReleaseForgeRepositoryMismatch {
        configured: String,
        requested: String,
        /// The requested repository is `--artifact-repository`, not read from a release intent.
        from_flag: bool,
    },

    #[error("product release planning requires --orchestration-revision and --artifact-repository")]
    #[diagnostic(code(E231), help("pass both --orchestration-revision and --artifact-repository"))]
    ReleaseOrchestrationFlagsRequired,

    #[error("release intent declares no binary artifact slots and the manifest seals no Python distributions or npm tarballs; omit --artifact-manifest and --artifact-dir")]
    #[diagnostic(
        code(E232),
        help(
            "drop --artifact-manifest and --artifact-dir for an intent without binary artifact slots or sealed Python or npm packages"
        )
    )]
    ReleaseUnexpectedArtifactInputs,

    #[error("release intent declares binary artifact slots or seals Python distributions or npm tarballs; provide both --artifact-manifest and --artifact-dir")]
    #[diagnostic(
        code(E233),
        help("pass both --artifact-manifest and --artifact-dir containing the built binary assets, Python distributions, or npm tarballs")
    )]
    ReleaseMissingArtifactInputs,

    #[error("cannot issue terminal release receipt: {detail}")]
    #[diagnostic(
        code(E235),
        help("re-run `callisto release execute`; it adopts effects that already landed")
    )]
    ReleaseReceiptIssue { detail: String },

    #[error("invalid release intent {path}: {detail}")]
    #[diagnostic(code(E236), help("re-run `callisto release plan` to derive a fresh intent"))]
    ReleaseIntentInvalid { path: String, detail: String },

    #[error("invalid artifact manifest {path}: {detail}")]
    #[diagnostic(code(E237), help("re-run `callisto release artifact-manifest` to regenerate it"))]
    ArtifactManifestFileInvalid { path: String, detail: String },

    #[error("invalid JSON in {path}: {detail}")]
    #[diagnostic(code(E238), help("check the file is complete, well-formed JSON"))]
    ReleaseJsonInvalid { path: String, detail: String },

    #[error("this workspace cannot release locally: {reason}")]
    #[diagnostic(
        code(E239),
        help("release it from CI: `callisto init --workflow` generates a workflow for the targets it supports; a hand-written workflow runs `callisto release plan`, `callisto release artifact-manifest`, then `callisto release execute`; `callisto release --dry-run` still previews it locally")
    )]
    ReleaseRequiresCiRoute { reason: String },

    #[error("refusing to prompt interactively: prompts need a terminal on stdin and stderr and `--format text`, so init needs flags; missing: {}", .missing.join(", "))]
    #[diagnostic(
        code(E240),
        help("re-run `callisto init --yes` with the listed flags, or run it in a terminal to be asked")
    )]
    InitRequiresYes { missing: Vec<&'static str> },

    #[error(
        "`.changeset/config.json` leaves access restricted, but callisto would publish {} as public",
        .packages.join(", ")
    )]
    #[diagnostic(
        code(E342),
        help("set `publishConfig.access` in each listed package.json (`restricted` keeps it private to the scope, `public` confirms it), or pass --yes to publish them as public")
    )]
    InitChangesetsAccess { packages: Vec<String> },

    #[error("init --yes is missing required flag(s): {}", .missing.join(", "))]
    #[diagnostic(code(E241), help("supply the listed flags; see `callisto init --help`"))]
    InitMissingFlags { missing: Vec<&'static str> },

    #[error("--workflow and --no-workflow are mutually exclusive")]
    #[diagnostic(code(E242), help("pass only one of --workflow or --no-workflow"))]
    InitWorkflowFlagsConflict,

    #[error("`--{flag}` only applies with --artifact-target")]
    #[diagnostic(
        code(E298),
        help("drop --{flag}, or pass --artifact-target to ship the product's binaries")
    )]
    InitFlagRequiresArtifactTarget { flag: &'static str },

    #[error(
        "`--{flag}` requires a hosted `origin` remote, and {}",
        match not_hosted { Some(reason) => format!("the configured one is not hosted: {reason}"), None => "none is configured".to_owned() }
    )]
    #[diagnostic(
        code(E299),
        help(
            "{}",
            if not_hosted.is_some() {
                format!("use {HOSTED_ORIGIN_FORMS}: inspect with `git remote get-url --push --all origin`, fix with `git remote set-url --push origin <url>`, then re-run init")
            } else {
                "add the repository's remote as `origin` (`git remote add origin <url>`), then re-run init".to_owned()
            }
        )
    )]
    InitFlagRequiresOrigin {
        flag: &'static str,
        not_hosted: Option<&'static str>,
    },

    #[error("workspace is already in pre-release mode")]
    #[diagnostic(code(E243), help("run `callisto pre exit` first"))]
    PreAlreadyActive,

    #[error("workspace is not in pre-release mode")]
    #[diagnostic(code(E244), help("callisto pre enter <tag>"))]
    PreNotActive,

    #[error("invalid package spec `{spec}`; expected `package-name:severity`")]
    #[diagnostic(code(E270), help("pass a colon-separated pair, for example `cargo/foo:patch`"))]
    AddInvalidPackageSpec { spec: String },

    #[error("Invalid severity `{value}`. Must be none, patch, minor, or major.")]
    #[diagnostic(code(E271), help("pass one of: none, patch, minor, major"))]
    InvalidSeverity { value: String },

    #[error("no packages found in workspace")]
    #[diagnostic(
        code(E272),
        help("check that callisto.toml and package manifests are discoverable from the current directory")
    )]
    AddNoPackagesInWorkspace,

    #[error("no packages selected for changeset")]
    #[diagnostic(
        code(E273),
        help("select at least one package, or pass `--package` flags instead of running interactively")
    )]
    AddNoPackagesSelected,

    #[error("--summary is required when specifying packages via --package in non-interactive mode")]
    #[diagnostic(code(E274), help("pass `--summary \"description\"` alongside `--package`"))]
    AddSummaryRequired,

    #[error("package `{package}` is listed more than once in `--package`")]
    #[diagnostic(code(E329), help("pass each package once, with the one severity the change needs"))]
    AddDuplicatePackage { package: String },

    #[error("--summary cannot be empty")]
    #[diagnostic(code(E275), help("provide a non-empty description of the change"))]
    AddSummaryEmpty,

    #[error("--{flag} writes a file; remove --dry-run or drop --{flag}")]
    #[diagnostic(code(E276), help("remove --dry-run, or drop --{flag}"))]
    VersionEmitDryRun { flag: &'static str },

    #[error("--strict: workspace graph has error diagnostics:\n{}", .messages.join("\n"))]
    #[diagnostic(
        code(E277),
        help("resolve each listed diagnostic, or drop --strict if it is expected")
    )]
    StrictDiagnosticsPresent { messages: Vec<String> },

    #[error("pre-release tag cannot be empty")]
    #[diagnostic(code(E279), help("pass a non-empty tag, for example `callisto pre enter beta`"))]
    PreTagEmpty,

    #[error("workspace is not in pre-release mode (already exited)")]
    #[diagnostic(code(E280), help("run `callisto version` to finalize the release"))]
    PreAlreadyExited,

    #[error("--{flag} is not valid JSON: {detail}")]
    #[diagnostic(code(E281), help("check the JSON is well-formed and matches the expected schema"))]
    ReleasePrArgJsonInvalid { flag: &'static str, detail: String },

    #[error("no such subcommand `{name}`")]
    #[diagnostic(code(E283), help("run `callisto --help` to list commands"))]
    HelpUnknownCommand { name: String },
}

impl From<std::io::Error> for CliError {
    fn from(source: std::io::Error) -> Self {
        CliError::Io { source, path: None }
    }
}

impl CliError {
    /// The filesystem path this error concerns, when it carries a structured one (a `PathBuf` field, here or in
    /// a wrapped graph or config error). Variants that only embed a path in their message text stay `None`.
    fn path(&self) -> Option<&std::path::Path> {
        match self {
            CliError::Io { path, .. } => path.as_deref(),
            CliError::ReleaseIntentSchemaUnsupported { path, .. } => Some(path),
            CliError::Graph(error) => error.path(),
            CliError::Config(error) => error.path(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
