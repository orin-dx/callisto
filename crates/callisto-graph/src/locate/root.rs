use std::path::{Path, PathBuf};

use callisto_model::vcs::{GitAccess, VcsError};
use callisto_model::{CommandRunner, ManifestFormat};

use crate::locate::membership::{parse_error, read_root_manifest};
use crate::locate::LocateError;

/// Finds the root between `start` and its Git toplevel (never above it): the nearest workspace marker (a
/// `callisto.toml` counts), else the outermost package manifest so vendored packages can't shadow it.
///
/// The toplevel comes from `git rev-parse --show-toplevel` (via `runner`), not a hand-rolled
/// walk for a `.git` entry -- `git` alone honors `GIT_DIR`/`GIT_WORK_TREE`/
/// `GIT_CEILING_DIRECTORIES` the way every other Git-aware tool does.
pub fn find_workspace_root(start: &Path, runner: &dyn CommandRunner) -> Result<PathBuf, LocateError> {
    let canonical = dunce::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
    let toplevel = GitAccess::new(&canonical, runner).toplevel().map_err(|e| match &e {
        VcsError::Git(message) if message.to_lowercase().contains("not a git repository") => {
            LocateError::NotAGitRepository {
                start: start.to_path_buf(),
            }
        }
        _ => LocateError::from(e),
    })?;
    let range = || canonical.ancestors().take_while(|dir| dir.starts_with(&toplevel));
    for dir in range() {
        if is_workspace_root(dir)? {
            return Ok(dir.to_path_buf());
        }
    }
    let mut outermost = None;
    for dir in range() {
        if is_package_root(dir)? {
            outermost = Some(dir);
        }
    }
    outermost
        .map(Path::to_path_buf)
        .ok_or_else(|| LocateError::WorkspaceRootNotFound {
            start: start.to_path_buf(),
            toplevel: toplevel.clone(),
        })
}

/// Loads `dir/Cargo.toml` as a TOML document, or `None` if it does not exist. A manifest that cannot be read or
/// parsed is an error: skipping it would let the search settle on a different root.
fn cargo_document(dir: &Path) -> Result<Option<toml_edit::DocumentMut>, LocateError> {
    let path = dir.join(ManifestFormat::CargoToml.file_name());
    read_root_manifest(&path)?
        .map(|content| {
            content
                .parse::<toml_edit::DocumentMut>()
                .map_err(|error| parse_error(&path, error.to_string()))
        })
        .transpose()
}

fn path_exists(path: &Path) -> Result<bool, LocateError> {
    callisto_model::strict_fs::exists(path).map_err(|error| LocateError::ManifestReadError {
        path: path.to_path_buf(),
        message: error.to_string(),
    })
}

/// A single-package repository root: `Cargo.toml` with `[package]`, `package.json`, or `pyproject.toml`.
fn is_package_root(dir: &Path) -> Result<bool, LocateError> {
    // Parsed, so a comment that mentions the name does not count; any spelling of the table does.
    if cargo_document(dir)?.is_some_and(|doc| doc.get("package").is_some_and(toml_edit::Item::is_table_like)) {
        return Ok(true);
    }
    Ok(path_exists(&dir.join(ManifestFormat::PackageJson.file_name()))?
        || path_exists(&dir.join(ManifestFormat::PyprojectToml.file_name()))?)
}

fn is_workspace_root(dir: &Path) -> Result<bool, LocateError> {
    if cargo_document(dir)?.is_some_and(|doc| callisto_manifests::declares_workspace(&doc)) {
        return Ok(true);
    }

    let pkg_json = dir.join(ManifestFormat::PackageJson.file_name());
    if let Some(content) = read_root_manifest(&pkg_json)? {
        let value = serde_json::from_str::<serde_json::Value>(&content)
            .map_err(|error| parse_error(&pkg_json, error.to_string()))?;
        if value.get("workspaces").is_some() {
            return Ok(true);
        }
    }

    Ok(path_exists(&dir.join(crate::workspace_owner::PNPM_WORKSPACE_MANIFEST))?
        || dir.join(".moon").is_dir()
        || path_exists(&dir.join(crate::config::resolve::CONFIG_FILE))?)
}

#[cfg(test)]
mod tests;
