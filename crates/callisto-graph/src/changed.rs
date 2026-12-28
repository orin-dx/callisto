use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use callisto_model::vcs::{GitAccess, VcsError};
use callisto_model::{Package, PackageId};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

use crate::commands::release_decision::{normalized_git_path, object_at};
use crate::config::GroupTable;
use crate::error::GraphError;
use crate::tags::TagIndex;

pub fn package_paths(pkg: &Package) -> Vec<PathBuf> {
    let mut set = std::collections::BTreeSet::new();
    for m in &pkg.manifests {
        if let Some(parent) = m.path.parent() {
            if parent.as_os_str().is_empty() {
                set.insert(PathBuf::from("."));
            } else {
                set.insert(parent.to_path_buf());
            }
        }
    }
    set.into_iter().collect()
}

/// What changed between where a ref and `HEAD` diverged and the working tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedSince {
    /// Packages with a changed file outside the changesets directory; a file belongs to the package whose directory
    /// holds it most closely.
    pub packages: BTreeSet<PackageId>,
    /// Ids of the changesets changed in that span, the only ones that can account for those packages.
    pub changesets: BTreeSet<String>,
}

/// [`ChangedSince`] for `since`, untracked files included. Three git processes, however many packages there are.
pub fn changed_since_ref(
    packages: &[&Package],
    git: &GitAccess<'_>,
    since: &str,
    changesets_dir: &Path,
) -> Result<ChangedSince, GraphError> {
    let target = format!("{since}^{{commit}}");
    let Some(base) = git.merge_base(&target, "HEAD")? else {
        return Err(GraphError::Vcs(VcsError::RefNotFound {
            ref_name: since.to_string(),
        }));
    };
    let mut paths = git.paths_differing_from(&base, &[])?;
    paths.extend(git.untracked_paths()?);

    let specs: Vec<Vec<PathBuf>> = packages.iter().map(|pkg| package_paths(pkg)).collect();
    let owners = SpecIndex::new(&specs);
    let mut changed = ChangedSince::default();
    for path in &paths {
        if let Ok(inside) = path.strip_prefix(changesets_dir) {
            // Only a direct child is a changeset the loader reads.
            if inside.components().count() == 1
                && inside.extension().is_some_and(|ext| ext == "md")
                && let Some(id) = inside.file_stem().and_then(|stem| stem.to_str())
            {
                changed.changesets.insert(id.to_owned());
            }
            continue;
        }
        if let Some(owner) = owners.closest_owner_of(path) {
            changed.packages.insert(packages[owner].id.clone());
        }
    }
    Ok(changed)
}

/// Whether each of `packages` changed since its last tag: a directory of the package holds different files than it did
/// at the tag, or its tracked files have uncommitted changes. An untagged package counts as changed. A change that was
/// made and then reverted leaves the package as it was released, so it is not a change.
///
/// Directories are compared by git tree id, all asked for in one `git cat-file --batch-check`, so the cost does not
/// grow with the number of commits. Uncommitted changes come from one `git diff`.
pub fn changed_since_last_tag(
    packages: &[&Package],
    tags: &TagIndex,
    git: &GitAccess<'_>,
) -> Result<BTreeMap<PackageId, bool>, GraphError> {
    let mut changed = BTreeMap::new();
    let mut tagged = Vec::new();
    for pkg in packages {
        match tags.last_tag(&pkg.id) {
            Some(last) => tagged.push((*pkg, last.name.as_str())),
            None => {
                changed.insert(pkg.id.clone(), true);
            }
        }
    }
    if tagged.is_empty() {
        return Ok(changed);
    }

    let specs: Vec<Vec<PathBuf>> = tagged.iter().map(|(pkg, _)| package_paths(pkg)).collect();
    let mut differs = vec![false; tagged.len()];
    // Each package directory is asked for twice, at its tag and at `HEAD`; `pair_owners` says whose pair it is.
    let mut objects = Vec::new();
    let mut pair_owners = Vec::new();
    for (index, ((_, tag), directories)) in tagged.iter().zip(&specs).enumerate() {
        let Some(commit) = tags.commit_of(git, tag)? else {
            // A tag that does not end at a commit cannot be compared, so the package is proposed for release.
            differs[index] = true;
            continue;
        };
        for directory in directories {
            let directory = normalized_git_path(directory)?;
            objects.push(object_at(commit.as_str(), &directory));
            objects.push(object_at("HEAD", &directory));
            pair_owners.push(index);
        }
    }
    let ids = git.object_ids(&objects)?;
    for (pair, &owner) in pair_owners.iter().enumerate() {
        if ids[2 * pair] != ids[2 * pair + 1] {
            differs[owner] = true;
        }
    }

    // Uncommitted changes count for every package they touch; a diff that could not run counts as changed.
    let uncommitted = match git.paths_differing_from("HEAD", &[]) {
        Ok(paths) => Some(paths),
        Err(VcsError::Command(e)) => return Err(VcsError::Command(e).into()),
        Err(_) => None,
    };
    let owners = SpecIndex::new(&specs);
    let mut dirty = vec![uncommitted.is_none(); tagged.len()];
    for path in uncommitted.iter().flatten() {
        owners.owners_of(path, |package| dirty[package] = true);
    }
    for (index, (pkg, _)) in tagged.iter().enumerate() {
        changed.insert(pkg.id.clone(), differs[index] || dirty[index]);
    }
    Ok(changed)
}

/// Paths whose edits do not change what ships: tests, benches, examples, snapshots and Markdown.
pub const DEFAULT_IGNORED_PATHS: &[&str] = &["tests/", "benches/", "examples/", "*.snap", "*.md", "CHANGELOG.md"];

/// Files under each package's directories that differ between its last tag and `HEAD` or the working tree, minus the
/// `ignore` patterns (a trailing `/` names a directory at any depth, anything else a file glob; `*` stays within one
/// path component). An untagged package, or one whose tag is not a commit, yields all its tracked files. Multiple
/// distinct tag commits are diffed against `HEAD` in a single batched `git diff-tree --stdin` process.
pub fn changed_source_files_since_last_tag(
    packages: &[&Package],
    tags: &TagIndex,
    git: &GitAccess<'_>,
    ignore: &[&str],
) -> Result<BTreeMap<PackageId, Vec<PathBuf>>, GraphError> {
    let ignored = ignore_set(ignore);
    // `None` is the group with nothing to diff against.
    let mut by_base: BTreeMap<Option<String>, Vec<&Package>> = BTreeMap::new();
    for pkg in packages {
        let base = match tags.last_tag(&pkg.id) {
            Some(last) => tags.commit_of(git, last.name.as_str())?,
            None => None,
        };
        by_base
            .entry(base.map(|commit| commit.as_str().to_owned()))
            .or_default()
            .push(pkg);
    }

    let commit_bases: Vec<&str> = by_base.keys().filter_map(Option::as_deref).collect();
    let batched = if commit_bases.len() > 1 {
        if let Some(head) = git.resolve_commit("HEAD")? {
            let worktree_dirty = git.paths_differing_from("HEAD", &[])?;
            let dirty_set: BTreeSet<PathBuf> = worktree_dirty.into_iter().collect();
            let diff_to_head = git.paths_differing_between_batch(&commit_bases, head.as_str())?;
            Some((diff_to_head, dirty_set))
        } else {
            None
        }
    } else {
        None
    };

    let mut result = BTreeMap::new();
    for (base, group) in &by_base {
        let specs: Vec<Vec<PathBuf>> = group.iter().map(|pkg| package_paths(pkg)).collect();
        let index = SpecIndex::new(&specs);
        let listed = match base {
            None => git.tracked_paths()?,
            Some(commit) => match &batched {
                Some((diff_to_head, dirty_set)) => {
                    let mut paths: Vec<PathBuf> = diff_to_head.get(commit).cloned().unwrap_or_default();
                    if !dirty_set.is_empty() {
                        // A dirty worktree file may have changed since HEAD or reverted back to `commit`; re-diff only
                        // the dirty files belonging to this group so clean bases need zero extra processes.
                        let group_dirty: Vec<PathBuf> = dirty_set
                            .iter()
                            .filter(|path| {
                                let mut owned = false;
                                index.owners_of(path, |_| owned = true);
                                owned
                            })
                            .cloned()
                            .collect();
                        if !group_dirty.is_empty() {
                            paths.retain(|path| !dirty_set.contains(path));
                            paths.extend(git.paths_differing_from(commit, &group_dirty)?);
                        }
                    }
                    paths
                }
                None => git.paths_differing_from(commit, &specs.concat())?,
            },
        };
        // A file belongs to every package whose directory contains it.
        let mut owned: Vec<BTreeSet<PathBuf>> = vec![BTreeSet::new(); group.len()];
        for path in listed.into_iter().filter(|path| !ignored.is_match(path)) {
            index.owners_of(&path, |package| {
                owned[package].insert(path.clone());
            });
        }
        for (pkg, files) in group.iter().zip(owned) {
            result.insert(pkg.id.clone(), files.into_iter().collect());
        }
    }
    Ok(result)
}

/// The `ignore` patterns as one matcher over workspace-relative paths.
fn ignore_set(ignore: &[&str]) -> GlobSet {
    let mut set = GlobSetBuilder::new();
    for pattern in ignore {
        let glob = match pattern.strip_suffix('/') {
            Some(directory) => format!("**/{directory}/**"),
            None => format!("**/{pattern}"),
        };
        set.add(
            GlobBuilder::new(&glob)
                .literal_separator(true)
                .build()
                .expect("callers pass ignore patterns that are valid globs"),
        );
    }
    set.build().expect("a set of valid globs builds")
}

/// Whether `id` is released with `covered`: it is covered itself, or a member of its fixed group is. Linked groups
/// release only their own changed members, so a releasing linked sibling does not cover an unchanged one.
pub fn is_covered(id: &PackageId, covered: &BTreeSet<PackageId>, groups: &GroupTable) -> bool {
    covered.contains(id)
        || groups
            .fixed_of
            .get(id)
            .and_then(|name| groups.fixed.get(name))
            .is_some_and(|group| group.package_members().any(|member| covered.contains(member)))
}

/// Packages with a changed source file that nothing releases: not [covered](is_covered).
pub fn uncovered_changes(
    changed: &BTreeMap<PackageId, Vec<PathBuf>>,
    covered: &BTreeSet<PackageId>,
    groups: &GroupTable,
) -> Vec<PackageId> {
    changed
        .iter()
        .filter(|(id, files)| !files.is_empty() && !is_covered(id, covered, groups))
        .map(|(id, _)| id.clone())
        .collect()
}

/// The changed source files of the packages in `packages` that nothing releases, without a git process per package.
/// Covered packages are skipped outright, whether or not they changed; the rest are told apart by tree id in a fixed
/// number of processes, and only a package that really changed pays for its own file listing.
pub fn changed_source_files_of_uncovered(
    packages: &[&Package],
    tags: &TagIndex,
    git: &GitAccess<'_>,
    covered: &BTreeSet<PackageId>,
    groups: &GroupTable,
    ignore: &[&str],
) -> Result<BTreeMap<PackageId, Vec<PathBuf>>, GraphError> {
    let candidates: Vec<&Package> = packages
        .iter()
        .copied()
        .filter(|package| !is_covered(&package.id, covered, groups))
        .collect();
    let touched = changed_since_last_tag(&candidates, tags, git)?;
    let changed: Vec<&Package> = candidates
        .into_iter()
        .filter(|package| touched.get(&package.id).copied().unwrap_or(false))
        .collect();
    changed_source_files_since_last_tag(&changed, tags, git, ignore)
}

/// Which packages a path belongs to: those with a spec that is an ancestor directory of it, and those with the `.`
/// spec, which every path falls under.
pub(crate) struct SpecIndex<'a> {
    by_directory: std::collections::HashMap<&'a Path, Vec<usize>>,
    everywhere: Vec<usize>,
}

impl<'a> SpecIndex<'a> {
    pub(crate) fn new(specs: &'a [Vec<PathBuf>]) -> Self {
        let mut by_directory: std::collections::HashMap<&Path, Vec<usize>> = std::collections::HashMap::new();
        let mut everywhere = Vec::new();
        for (package, package_specs) in specs.iter().enumerate() {
            for spec in package_specs {
                if spec.as_path() == Path::new(".") {
                    everywhere.push(package);
                } else {
                    by_directory.entry(spec.as_path()).or_default().push(package);
                }
            }
        }
        SpecIndex {
            by_directory,
            everywhere,
        }
    }

    pub(crate) fn owners_of(&self, path: &Path, mut found: impl FnMut(usize)) {
        for &package in &self.everywhere {
            found(package);
        }
        for directory in path.ancestors() {
            for &package in self.by_directory.get(directory).into_iter().flatten() {
                found(package);
            }
        }
    }

    /// The package whose directory holds `path` most closely (deepest matching ancestor, else the last `.` package).
    pub(crate) fn closest_owner_of(&self, path: &Path) -> Option<usize> {
        for directory in path.ancestors() {
            if let Some(owners) = self.by_directory.get(directory)
                && let Some(&package) = owners.last()
            {
                return Some(package);
            }
        }
        self.everywhere.last().copied()
    }
}

#[cfg(test)]
mod tests;
