//! The workspace that owns a package, resolved once and used everywhere a command must run "in the workspace".
//!
//! Each tool reads its project configuration (`.npmrc`, registries, credentials) from the directory it runs in, and a
//! lockfile sits beside the workspace root. If publishing, observing and refreshing each
//! guessed that directory their own way they could disagree about it, so they all ask here. The owner is the nearest
//! directory at or above the package whose manifest declares a workspace, the same declaration discovery reads; only for
//! a package no workspace declares does a lockfile or marker file decide.

use std::path::{Path, PathBuf};

use crate::error::GraphError;
use crate::locate::{declares_npm_workspace, declares_python_workspace};

/// Files that mark a directory as the root of an npm-family project even though no workspace is declared in it.
pub(crate) use callisto_manifests::npm::NPM_LOCKFILES;
pub(crate) const PYPI_LOCKFILES: [&str; 4] = ["uv.lock", "poetry.lock", "pdm.lock", "Pipfile.lock"];

const NPM_MARKERS: [&str; NPM_LOCKFILES.len() + 1] = {
    let mut markers = [""; NPM_LOCKFILES.len() + 1];
    let mut i = 0;
    while i < NPM_LOCKFILES.len() {
        markers[i] = NPM_LOCKFILES[i];
        i += 1;
    }
    markers[NPM_LOCKFILES.len()] = "pnpm-workspace.yaml";
    markers
};

/// The npm workspace directory, relative to `root`, that owns the package at `package_dir`.
///
/// # Errors
///
/// A manifest or marker on the way up cannot be read or understood.
pub(crate) fn npm_workspace_dir(root: &Path, package_dir: &Path) -> Result<PathBuf, GraphError> {
    owner(root, package_dir, declares_npm_workspace, &NPM_MARKERS)
}

/// The Python (uv) workspace directory, relative to `root`, that owns the package at `package_dir`.
///
/// # Errors
///
/// A manifest or marker on the way up cannot be read or understood.
pub(crate) fn python_workspace_dir(root: &Path, package_dir: &Path) -> Result<PathBuf, GraphError> {
    owner(root, package_dir, declares_python_workspace, &PYPI_LOCKFILES)
}

fn owner(
    root: &Path,
    package_dir: &Path,
    declares: impl Fn(&Path) -> Result<bool, crate::locate::LocateError>,
    markers: &[&str],
) -> Result<PathBuf, GraphError> {
    for dir in package_dir.ancestors() {
        if declares(&root.join(dir))? {
            return Ok(relative(dir));
        }
    }
    for dir in package_dir.ancestors() {
        for marker in markers {
            let path = root.join(dir).join(marker);
            let present = callisto_model::strict_fs::exists(&path).map_err(|error| GraphError::ReleaseInputRead {
                path: path.clone(),
                message: error.to_string(),
            })?;
            if present {
                return Ok(relative(dir));
            }
        }
    }
    Ok(PathBuf::new())
}

/// `.` is the root, spelled as an empty path like everywhere else a directory is relative to it.
fn relative(dir: &Path) -> PathBuf {
    if dir == Path::new(".") {
        PathBuf::new()
    } else {
        dir.to_path_buf()
    }
}

#[cfg(test)]
mod tests;
