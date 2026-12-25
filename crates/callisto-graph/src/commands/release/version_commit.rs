//! The commit that set a package's version, so a rerun after a half-finished release cannot tag later code.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use callisto_manifests::{read_effective_version, WorkspaceReads};
use callisto_model::vcs::GitAccess;
use callisto_model::{ManifestDecl, ManifestError, ReleaseDecisionV1, ReleasePackageId, Version};

use crate::changed::package_paths;
use crate::commands::git_batch::{batch_blobs, BatchBlob};
use crate::{DependencyResolver, GraphError, Workspace};

/// A package whose files differ from the commit that set the version it is about to release, or whose version
/// commit could not be found. Carries every non-resumable distribution so dual-manifest packages probe all of them.
pub(super) struct MovedPast {
    pub packages: Vec<ReleasePackageId>,
    pub version: String,
    /// `None` when no commit on the first-parent history sets this version.
    pub version_commit: Option<String>,
}

/// The selected packages that differ from the commit that set their release version, or whose version commit is
/// unknown. `resumable` packages are tagged on HEAD already.
///
/// A package is compared by tree content, so a revert or a change made only inside a merge commit counts the same as
/// a plain commit. The caller refuses only the ones whose version the registry already holds.
pub(super) fn packages_moved_past_their_version<R: callisto_model::CommandRunner, D: DependencyResolver>(
    workspace: &Workspace<'_, R, D>,
    decision: &ReleaseDecisionV1,
    resumable: &BTreeSet<ReleasePackageId>,
) -> Result<Vec<MovedPast>, GraphError> {
    let git = workspace.git_access();
    let mut first_entry = BTreeMap::new();
    for (position, entry) in decision.entries().iter().enumerate() {
        if !resumable.contains(&entry.package) {
            first_entry.entry(&entry.package).or_insert(position);
        }
    }
    let mut candidates = Vec::new();
    for package in workspace.graph.packages() {
        let ids = crate::commands::release_decision::release_package_ids(&workspace.identity, package)?;
        let mut non_resumable: Vec<(usize, ReleasePackageId)> = ids
            .into_iter()
            .filter_map(|id| first_entry.get(&id).map(|&position| (position, id)))
            .collect();
        if non_resumable.is_empty() {
            continue;
        }
        non_resumable.sort_by_key(|(position, _)| *position);
        let entry = &decision.entries()[non_resumable[0].0];
        let packages: Vec<ReleasePackageId> = non_resumable.into_iter().map(|(_, id)| id).collect();
        // A package with no manifest has no version to have been set.
        if let Some(manifest) = package.canonical_manifests().next() {
            candidates.push((package, entry, packages, manifest));
        }
    }

    // Every manifest at `HEAD` in one read, every package's history in one log, and each package's newest candidate
    // commit with its parent in one more read; a package whose newest candidate is not the answer reads on its own.
    let reads = RevReads::new(git);
    let at_head: Vec<(String, PathBuf)> = candidates
        .iter()
        .map(|(_, _, _, manifest)| ("HEAD".to_owned(), manifest.path.clone()))
        .collect();
    reads.preload(&at_head)?;
    let mut heads = Vec::with_capacity(candidates.len());
    for (_, _, _, manifest) in &candidates {
        heads.push(effective_version_at(&reads, "HEAD", manifest)?);
    }
    let paths: Vec<Vec<PathBuf>> = candidates
        .iter()
        .zip(&heads)
        .map(|((_, _, _, manifest), head)| {
            head.as_ref()
                .map_or_else(Vec::new, |head| version_paths(manifest, head))
        })
        .collect();
    let all_paths: Vec<PathBuf> = paths
        .iter()
        .flatten()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let touches = git.first_parent_commits_by_path(&all_paths)?;
    let histories: Vec<Vec<&str>> = paths.iter().map(|paths| touches.touching(paths)).collect();
    let newest: Vec<(String, PathBuf)> = histories
        .iter()
        .zip(&paths)
        .filter_map(|(history, paths)| Some((*history.first()?, paths)))
        .flat_map(|(commit, paths)| {
            [commit.to_owned(), format!("{commit}^")]
                .into_iter()
                .flat_map(move |rev| paths.iter().map(move |path| (rev.clone(), path.clone())))
        })
        .collect();
    reads.preload(&newest)?;
    let work: Vec<_> = candidates.iter().zip(&heads).zip(&histories).collect();
    let version_commits = super::capability::in_parallel(&work, |(((_, entry, _, manifest), head), history)| {
        // A manifest that is not committed has no history to compare; the clean-tree rule covers it.
        let Some(head) = head else {
            return Ok(None);
        };
        commit_setting_version(&reads, history, manifest, head, &entry.target_version).map(Some)
    });
    let mut checked = Vec::new();
    for ((package, entry, packages, _), version_commit) in candidates.into_iter().zip(version_commits) {
        if let Some(version_commit) = version_commit? {
            checked.push((package, entry, packages, version_commit));
        }
    }

    // A package is compared by tree content: each of its directories at the version commit and at `HEAD`, by object id,
    // all asked for in one read.
    let mut objects = Vec::new();
    for (package, _, _, version_commit) in &checked {
        let Some(commit) = version_commit else {
            continue;
        };
        for directory in package_paths(package) {
            let directory = if directory.as_path() == std::path::Path::new(".") {
                String::new()
            } else {
                directory.to_string_lossy().into_owned()
            };
            objects.push(format!("{commit}:./{directory}"));
            objects.push(format!("HEAD:./{directory}"));
        }
    }
    let mut ids = git.object_ids(&objects)?.into_iter();
    let mut moved = Vec::new();
    for (package, entry, packages, version_commit) in checked {
        let unchanged = version_commit.is_some() && pairs_match(&mut ids, package_paths(package).len());
        if !unchanged {
            moved.push(MovedPast {
                packages,
                version: entry.target_version.render().to_owned(),
                version_commit,
            });
        }
    }
    Ok(moved)
}

/// Whether the next `pairs` (version commit, `HEAD`) object ids are all equal. Every pair is read even after one
/// differs, so the ids of the packages after this one stay aligned with their own directories.
fn pairs_match<T: PartialEq>(ids: &mut impl Iterator<Item = Option<T>>, pairs: usize) -> bool {
    let mut all_equal = true;
    for _ in 0..pairs {
        let at_version_commit = ids.next().flatten();
        let at_head = ids.next().flatten();
        all_equal &= at_version_commit == at_head;
    }
    all_equal
}

/// The newest first-parent commit whose manifest holds `version` while its parent's does not.
///
/// Only the manifest and, for an inherited version, the workspace manifest that declares it can set the version, so
/// those are the only paths walked. A history with no such commit gives `None`, never a guess.
fn commit_setting_version(
    reads: &RevReads<'_, '_>,
    history: &[&str],
    manifest: &ManifestDecl,
    head: &callisto_manifests::EffectiveManifestVersion,
    version: &Version,
) -> Result<Option<String>, GraphError> {
    let paths = version_paths(manifest, head);
    for commit in history {
        // A root commit has no parent, so the version was set there.
        let parent = format!("{commit}^");
        let wanted: Vec<(String, PathBuf)> = [*commit, parent.as_str()]
            .into_iter()
            .flat_map(|rev| paths.iter().map(move |path| (rev.to_owned(), path.clone())))
            .collect();
        reads.preload(&wanted)?;
        if effective_version_at(reads, commit, manifest)?
            .map(|found| found.version)
            .as_ref()
            != Some(version)
        {
            continue;
        }
        let before = effective_version_at(reads, &parent, manifest)?;
        if before.map(|found| found.version).as_ref() != Some(version) {
            return Ok(Some((*commit).to_owned()));
        }
    }
    Ok(None)
}

/// The paths whose history can set `manifest`'s version: the manifest and the file that declares an inherited one.
fn version_paths(manifest: &ManifestDecl, head: &callisto_manifests::EffectiveManifestVersion) -> Vec<PathBuf> {
    let mut paths = vec![manifest.path.clone()];
    if head.authority != manifest.path {
        paths.push(head.authority.clone());
    }
    paths
}

/// Manifest text by revision and path, fetched in batches and kept: the same file is wanted by many packages (an
/// inherited version's workspace manifest) and at both a commit and its parent.
struct RevReads<'g, 'r> {
    git: &'g GitAccess<'r>,
    cache: Mutex<BTreeMap<(String, PathBuf), Option<String>>>,
}

impl<'g, 'r> RevReads<'g, 'r> {
    fn new(git: &'g GitAccess<'r>) -> Self {
        RevReads {
            git,
            cache: Mutex::new(BTreeMap::new()),
        }
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<(String, PathBuf), Option<String>>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Fetches every wanted `(revision, path)` not yet held with one `git cat-file --batch`.
    fn preload(&self, wanted: &[(String, PathBuf)]) -> Result<(), GraphError> {
        let missing: BTreeSet<&(String, PathBuf)> = {
            let held = self.entries();
            wanted.iter().filter(|key| !held.contains_key(*key)).collect()
        };
        if missing.is_empty() {
            return Ok(());
        }
        let objects: Vec<String> = missing
            .iter()
            .map(|(rev, path)| format!("{rev}:./{}", path.display()))
            .collect();
        let blobs = batch_blobs(self.git, &objects)?;
        let mut held = self.entries();
        for ((rev, path), blob) in missing.into_iter().zip(blobs) {
            let text = match blob {
                BatchBlob::Blob(text) => Some(text),
                BatchBlob::Missing => None,
            };
            held.insert((rev.clone(), path.clone()), text);
        }
        Ok(())
    }

    /// The text of `path` at `rev`, `None` when it has none there.
    fn text(&self, rev: &str, path: &std::path::Path) -> Result<Option<String>, GraphError> {
        let key = (rev.to_owned(), path.to_path_buf());
        if let Some(held) = self.entries().get(&key) {
            return Ok(held.clone());
        }
        self.preload(std::slice::from_ref(&key))?;
        Ok(self.entries().get(&key).cloned().flatten())
    }
}

/// The version `manifest` holds at `rev`, resolving a workspace-inherited one. A manifest that is absent, does not
/// parse or declares no version there gives `None`; a failing git read is an error.
fn effective_version_at(
    reads: &RevReads<'_, '_>,
    rev: &str,
    manifest: &ManifestDecl,
) -> Result<Option<callisto_manifests::EffectiveManifestVersion>, GraphError> {
    // `read_effective_version` reports manifest errors only, so a git failure is held here and returned after.
    let git_failure: RefCell<Option<GraphError>> = RefCell::new(None);
    let mut read = |path: &std::path::Path| -> Result<Option<String>, ManifestError> {
        Ok(reads.text(rev, path).unwrap_or_else(|error| {
            git_failure.borrow_mut().get_or_insert(error);
            None
        }))
    };
    let found = match read(&manifest.path)? {
        Some(source) => read_effective_version(
            manifest.format,
            &source,
            &manifest.path,
            &mut WorkspaceReads::default(),
            &mut read,
        )
        .ok()
        .flatten(),
        None => None,
    };
    match git_failure.into_inner() {
        Some(error) => Err(error),
        None => Ok(found),
    }
}

#[cfg(test)]
mod tests;
