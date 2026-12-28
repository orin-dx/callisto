//! The workspace that owns a package, resolved once and used everywhere a command must run "in the workspace".
//!
//! Each tool reads its project configuration (`.npmrc`, registries, credentials) from the directory it runs in, and a
//! lockfile sits beside the workspace root. If publishing, observing and refreshing each
//! guessed that directory their own way they could disagree about it, so they all ask here. The owner is the nearest
//! directory at or above the package whose manifest declares a workspace, the same declaration discovery reads; only for
//! a package no workspace declares does a lockfile or marker file decide.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::GraphError;
use crate::locate::{declares_npm_workspace, declares_python_workspace};

/// Files that mark a directory as the root of a project even though no workspace is declared in it.
pub(crate) use callisto_manifests::cargo::CARGO_LOCKFILE;
pub(crate) use callisto_manifests::npm::{NPM_LOCKFILES, NPM_WORKSPACE_MARKERS, PNPM_WORKSPACE_MANIFEST};
/// Python lockfiles Callisto refreshes after writing versions.
pub(crate) const PYPI_REFRESH_LOCKFILES: [&str; 3] = ["uv.lock", "poetry.lock", "pdm.lock"];
pub(crate) const PYPI_LOCKFILES: [&str; PYPI_REFRESH_LOCKFILES.len() + 1] = {
    let mut lockfiles = [""; PYPI_REFRESH_LOCKFILES.len() + 1];
    let mut i = 0;
    while i < PYPI_REFRESH_LOCKFILES.len() {
        lockfiles[i] = PYPI_REFRESH_LOCKFILES[i];
        i += 1;
    }
    lockfiles[PYPI_REFRESH_LOCKFILES.len()] = "Pipfile.lock";
    lockfiles
};

/// Caches ancestor workspace-declaration and marker probes across many packages in one workspace so shared parent
/// directories are parsed and stat-checked at most once.
#[derive(Debug, Default)]
pub(crate) struct WorkspaceOwnerCache {
    npm: EcosystemOwnerCache,
    python: EcosystemOwnerCache,
}

#[derive(Debug, Default)]
struct EcosystemOwnerCache {
    declares: HashMap<PathBuf, bool>,
    markers: HashMap<PathBuf, bool>,
    owners: HashMap<PathBuf, PathBuf>,
}

impl WorkspaceOwnerCache {
    /// The npm workspace directory, relative to `root`, that owns the package at `package_dir`.
    pub(crate) fn npm_workspace_dir(&mut self, root: &Path, package_dir: &Path) -> Result<PathBuf, GraphError> {
        self.npm
            .owner(root, package_dir, declares_npm_workspace, &NPM_WORKSPACE_MARKERS)
    }

    /// The Python (uv) workspace directory, relative to `root`, that owns the package at `package_dir`.
    pub(crate) fn python_workspace_dir(&mut self, root: &Path, package_dir: &Path) -> Result<PathBuf, GraphError> {
        self.python
            .owner(root, package_dir, declares_python_workspace, &PYPI_LOCKFILES)
    }
}

impl EcosystemOwnerCache {
    fn owner(
        &mut self,
        root: &Path,
        package_dir: &Path,
        declares: impl Fn(&Path) -> Result<bool, crate::locate::LocateError>,
        markers: &[&str],
    ) -> Result<PathBuf, GraphError> {
        if let Some(known) = self.owners.get(package_dir) {
            return Ok(known.clone());
        }
        let resolved = self.resolve_owner(root, package_dir, declares, markers)?;
        self.owners.insert(package_dir.to_path_buf(), resolved.clone());
        Ok(resolved)
    }

    fn resolve_owner(
        &mut self,
        root: &Path,
        package_dir: &Path,
        declares: impl Fn(&Path) -> Result<bool, crate::locate::LocateError>,
        markers: &[&str],
    ) -> Result<PathBuf, GraphError> {
        for dir in package_dir.ancestors() {
            let declared = match self.declares.get(dir) {
                Some(&known) => known,
                None => {
                    let found = declares(&root.join(dir))?;
                    self.declares.insert(dir.to_path_buf(), found);
                    found
                }
            };
            if declared {
                return Ok(relative(dir));
            }
        }
        for dir in package_dir.ancestors() {
            let has_marker = match self.markers.get(dir) {
                Some(&known) => known,
                None => {
                    let mut found = false;
                    for marker in markers {
                        let path = root.join(dir).join(marker);
                        if callisto_model::strict_fs::exists(&path).map_err(|error| GraphError::ReleaseInputRead {
                            path: path.clone(),
                            message: error.to_string(),
                        })? {
                            found = true;
                            break;
                        }
                    }
                    self.markers.insert(dir.to_path_buf(), found);
                    found
                }
            };
            if has_marker {
                return Ok(relative(dir));
            }
        }
        Ok(PathBuf::new())
    }
}

/// The npm workspace directory, relative to `root`, that owns the package at `package_dir`.
///
/// # Errors
///
/// A manifest or marker on the way up cannot be read or understood.
pub(crate) fn npm_workspace_dir(root: &Path, package_dir: &Path) -> Result<PathBuf, GraphError> {
    WorkspaceOwnerCache::default().npm_workspace_dir(root, package_dir)
}

/// The Python (uv) workspace directory, relative to `root`, that owns the package at `package_dir`.
///
/// # Errors
///
/// A manifest or marker on the way up cannot be read or understood.
#[cfg(test)]
pub(crate) fn python_workspace_dir(root: &Path, package_dir: &Path) -> Result<PathBuf, GraphError> {
    WorkspaceOwnerCache::default().python_workspace_dir(root, package_dir)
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
