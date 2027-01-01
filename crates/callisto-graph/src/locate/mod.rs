use std::path::PathBuf;

use callisto_model::ProjectRoot;

pub mod ignore_walk;
mod membership;
pub mod root;

pub use ignore_walk::IgnoreWalkLocator;
pub(crate) use membership::{declares_npm_workspace, declares_python_workspace, is_private_workspace_root};
pub use root::find_workspace_root;

pub trait ProjectLocator: Send + Sync {
    fn projects(&self) -> Result<Vec<ProjectRoot>, LocateError>;
    /// `projects()`, plus npm platform packages (`os`+`cpu`) outside the npm
    /// workspace's membership: candidates for platform-package attachment only.
    fn projects_and_platform_candidates(&self) -> Result<(Vec<ProjectRoot>, Vec<ProjectRoot>), LocateError> {
        Ok((self.projects()?, Vec::new()))
    }
}

#[derive(Clone, Debug, thiserror::Error, miette::Diagnostic, PartialEq, Eq)]
#[non_exhaustive]
pub enum LocateError {
    #[error("workspace root not found between `{}` and the Git repository root `{}`", .start.display(), .toplevel.display())]
    #[diagnostic(
        code(E030),
        help(
            "Callisto never searches above the Git repository root. Run `callisto init` there, or add a \
             callisto.toml, a workspace manifest (Cargo.toml with [workspace], package.json with a workspaces \
             field, pnpm-workspace.yaml, or a .moon directory) or a package manifest (Cargo.toml with [package], \
             package.json, or pyproject.toml) inside the repository."
        )
    )]
    WorkspaceRootNotFound { start: PathBuf, toplevel: PathBuf },

    #[error("`{}` is not inside a Git repository", .start.display())]
    #[diagnostic(
        code(E058),
        help("Callisto needs a Git repository: run `git init` in the workspace root.")
    )]
    NotAGitRepository { start: PathBuf },

    #[error("failed to walk filesystem under `{path}`: {message}")]
    #[diagnostic(
        code(E031),
        help("Check directory permissions and broken symlinks under `{}`.", path.display())
    )]
    Walk { path: PathBuf, message: String },

    #[error("project path `{path}` is outside the workspace root `{root}`")]
    #[diagnostic(
        code(E032),
        help("Keep all workspace member paths inside `{}`.", root.display())
    )]
    OutsideWorkspaceRoot { path: PathBuf, root: PathBuf },

    #[error("failed to parse manifest `{}`: {message}", .path.display())]
    #[diagnostic(
        code(E012),
        help("Fix the manifest's syntax; a workspace member's manifest is never skipped.")
    )]
    ManifestParseError { path: PathBuf, message: String },

    #[error("failed to read manifest `{}`: {message}", .path.display())]
    #[diagnostic(
        code(E010),
        help("Make the manifest readable UTF-8 text; a workspace member's manifest is never skipped.")
    )]
    ManifestReadError { path: PathBuf, message: String },

    #[error("invalid workspace membership in `{}`: {message}", .path.display())]
    #[diagnostic(
        code(E311),
        help(
            "Make `members`/`exclude` (Cargo, uv) or `workspaces`/`packages` (npm, pnpm) an array of valid glob strings; \
             Callisto will not guess which packages a malformed workspace admits."
        )
    )]
    InvalidMembership { path: PathBuf, message: String },

    #[error("package `{}` is reached through a symbolic link, which Git cannot stage", .path.display())]
    #[diagnostic(
        code(E312),
        help(
            "Replace the link with the real directory, or list it in a .gitignore under the workspace root so \
             discovery skips it; Callisto cannot commit a version bump to a file beneath a symbolic link."
        )
    )]
    SymlinkedPackage { path: PathBuf },

    /// A VCS operation failed during workspace location. This variant exists
    /// so that callers who need to distinguish filesystem-structure errors
    /// (WorkspaceRootNotFound, Walk) from VCS errors (e.g., a git repository
    /// that could not be opened or queried during locate) can do so.
    #[error("VCS error during workspace location: {0}")]
    #[diagnostic(
        code(E033),
        help("Check that Git is installed and the repository is accessible, then retry.")
    )]
    Vcs(Box<callisto_model::vcs::VcsError>),
}

impl From<callisto_model::vcs::VcsError> for LocateError {
    fn from(e: callisto_model::vcs::VcsError) -> Self {
        LocateError::Vcs(Box::new(e))
    }
}
