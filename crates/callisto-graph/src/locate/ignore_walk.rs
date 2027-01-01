use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use callisto_model::{workspace_relative, Ecosystem, PackageId, ProjectRoot};
use ignore::WalkBuilder;

use crate::parallel::map_in_parallel;

use crate::locate::membership;
use crate::locate::{find_workspace_root, LocateError, ProjectLocator};

pub struct IgnoreWalkLocator {
    root: PathBuf,
    skip: BTreeSet<&'static str>,
}

impl IgnoreWalkLocator {
    pub fn new(root: &Path) -> Self {
        let mut skip = BTreeSet::new();
        skip.insert("target");
        skip.insert("node_modules");
        skip.insert(".git");
        skip.insert(".moon");
        skip.insert("dist");

        let canonical = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        IgnoreWalkLocator { root: canonical, skip }
    }

    pub fn discover(start: &Path, runner: &dyn callisto_model::CommandRunner) -> Result<Self, LocateError> {
        let root = find_workspace_root(start, runner)?;
        Ok(Self::new(&root))
    }
}

impl ProjectLocator for IgnoreWalkLocator {
    fn projects(&self) -> Result<Vec<ProjectRoot>, LocateError> {
        Ok(self.projects_and_platform_candidates()?.0)
    }

    fn projects_and_platform_candidates(&self) -> Result<(Vec<ProjectRoot>, Vec<ProjectRoot>), LocateError> {
        let mut results = Vec::new();
        let mut platform_candidates = Vec::new();
        let cargo_membership = membership::read_cargo_membership(&self.root)?;
        let npm_membership = membership::read_npm_membership(&self.root)?;
        let python_membership = membership::read_python_membership(&self.root)?;
        let mut nested = membership::NestedMemberships::default();
        let walker = WalkBuilder::new(&self.root)
            .hidden(true)
            .git_ignore(true)
            // A workspace root below the Git toplevel has no `.git` of its own, but its `.gitignore` must still apply.
            .require_git(false)
            .parents(false)
            .max_depth(Some(32))
            // Links are followed only so a package beneath one can be named and rejected; the depth cap bounds a cycle.
            .follow_links(true)
            .filter_entry({
                let skip = self.skip.clone();
                move |entry| {
                    if let Some(name) = entry.file_name().to_str()
                        && skip.contains(name)
                    {
                        return false;
                    }
                    true
                }
            })
            .build_parallel();

        // Directories are listed on several threads and then sorted, so everything below sees one order.
        let (found, walked) = std::sync::mpsc::channel();
        walker.run(|| {
            let found = found.clone();
            Box::new(move |entry| {
                let directory = match entry {
                    // The entry already knows its type (the target's, for a link), so nothing is read again.
                    Ok(entry) if entry.file_type().is_some_and(|kind| kind.is_dir()) => Ok(entry.into_path()),
                    Ok(_) => return ignore::WalkState::Continue,
                    Err(error) => Err(error.to_string()),
                };
                // The receiver outlives the walk, so nothing is lost here.
                drop(found.send(directory));
                ignore::WalkState::Continue
            })
        });
        drop(found);
        let mut directories = Vec::new();
        let mut failures = Vec::new();
        for directory in walked {
            match directory {
                Ok(directory) => directories.push(directory),
                Err(message) => failures.push(message),
            }
        }
        // The smallest message, so a walk with several failures always reports the same one.
        if let Some(message) = failures.into_iter().min() {
            return Err(LocateError::Walk {
                path: self.root.clone(),
                message,
            });
        }
        directories.sort();

        // Reading and parsing the manifests is independent per directory, so it runs on several threads. Everything
        // that decides, reports or fails stays below, in path order.
        let first_pass = map_in_parallel(&directories, |directory| read_manifests(directory));

        for (path, (parsed, failures)) in directories.iter().map(PathBuf::as_path).zip(first_pass) {
            let rel = to_workspace_relative(path, &self.root)?;
            let is_root = rel == Path::new(".");
            let admits = |ecosystem: Ecosystem| match ecosystem {
                Ecosystem::Cargo => cargo_membership.admits(&rel, is_root),
                Ecosystem::Npm => npm_membership.admits(&rel, is_root),
                Ecosystem::Pypi => python_membership.admits(&rel, is_root),
            };
            // Own-path check for a *failed* manifest: only a real, explicit members/workspaces
            // match counts -- the admit-all fallback (no restriction present, e.g. because this
            // very manifest is the one that failed to parse) must not count as membership.
            let admits_explicitly = |ecosystem: Ecosystem| match ecosystem {
                Ecosystem::Cargo => cargo_membership.admits_explicitly(&rel, is_root),
                Ecosystem::Npm => npm_membership.admits_explicitly(&rel, is_root),
                Ecosystem::Pypi => python_membership.admits_explicitly(&rel, is_root),
            };

            // Explicit only, like `self_admitted`: a sibling admitted by the admit-all fallback does not make this a member.
            let any_sibling_admitted = parsed
                .iter()
                .any(|(ecosystem, _, identity)| identity.name.is_some() && admits_explicitly(*ecosystem));

            for (manifest_path, failure) in failures {
                // Determine which ecosystem this failed manifest belongs to from its
                // file name, to check its own membership independent of any sibling.
                let ecosystem = Ecosystem::CANONICAL.into_iter().find(|eco| {
                    Some(eco.canonical_manifest_format().file_name())
                        == manifest_path.file_name().and_then(|n| n.to_str())
                });
                let self_admitted = ecosystem.is_some_and(admits_explicitly);
                if self_admitted || any_sibling_admitted {
                    return Err(match failure {
                        ManifestFailure::Unreadable(message) => LocateError::ManifestReadError {
                            path: manifest_path,
                            message,
                        },
                        ManifestFailure::Unparseable(message) => LocateError::ManifestParseError {
                            path: manifest_path,
                            message,
                        },
                    });
                }
                crate::note::advise(
                    &mut std::io::stderr(),
                    format_args!("{}\n", unparseable_manifest_warning(&manifest_path, &failure)),
                );
            }

            for (ecosystem, content, identity) in parsed {
                let Some(name) = identity.name else {
                    continue;
                };

                // A private, versionless package.json that holds an npm workspace (the standard root layout,
                // e.g. `@changesets/cli`, or one below the root) declares a name only to hold `workspaces`; it
                // is never itself a released package, so it never becomes a project.
                if ecosystem == Ecosystem::Npm
                    && identity.version.is_none()
                    && callisto_manifests::npm_declares_private(&content)
                    && (is_root || membership::declares_npm_workspace(path)?)
                {
                    continue;
                }

                // A crate with no `version` (an xtask or other internal tool; Cargo reads it as 0.0.0 and cannot
                // publish it) has nothing to version or release, so it is not a package. One that inherits its
                // version from the workspace still is.
                if ecosystem == Ecosystem::Cargo && identity.version.is_none() {
                    crate::note::note_once(format!(
                        "note: skipping `{}`: it declares no version, so Callisto cannot version or release it",
                        rel.display()
                    ));
                    continue;
                }

                let admitted = admits(ecosystem)
                    && (is_root
                        || membership::nested_workspace_admits(&self.root, &rel, ecosystem, &content, &mut nested)?);
                let is_platform_candidate = !admitted
                    && ecosystem == Ecosystem::Npm
                    && callisto_manifests::npm_role_from_source(&content).is_some();
                if !admitted && !is_platform_candidate {
                    continue;
                }
                let manifest_file = ecosystem.canonical_manifest_format().file_name();
                reject_symlinked_package(&self.root, &rel, manifest_file)?;
                PackageId::prefixed(ecosystem, &name).map_err(|error| LocateError::ManifestParseError {
                    path: path.join(manifest_file),
                    message: format!("invalid package name `{name}`: {error}"),
                })?;
                let id = PackageId::parse(&name).map_err(|error| LocateError::ManifestParseError {
                    path: path.join(manifest_file),
                    message: format!("invalid package name `{name}`: {error}"),
                })?;
                let project = ProjectRoot {
                    id,
                    path: rel.clone(),
                    ecosystem,
                };
                if admitted {
                    results.push(project);
                } else {
                    platform_candidates.push(project);
                }
            }
        }

        results.sort_by(|a, b| (&a.path, a.ecosystem).cmp(&(&b.path, b.ecosystem)));
        platform_candidates.sort_by(|a, b| a.path.cmp(&b.path));
        Ok((results, platform_candidates))
    }
}

/// What reading a directory's canonical manifests found: those that parsed, and those that could not be read or parsed.
type DirectoryManifests = (
    Vec<(Ecosystem, String, callisto_manifests::ManifestIdentity)>,
    Vec<(PathBuf, ManifestFailure)>,
);

/// Reads and parses every canonical manifest present in `path`, so a parse failure can later check whether a *sibling*
/// manifest in the directory was admitted, not only its own ecosystem's membership.
fn read_manifests(path: &Path) -> DirectoryManifests {
    let mut parsed = Vec::new();
    let mut failures = Vec::new();
    for ecosystem in Ecosystem::CANONICAL {
        let format = ecosystem.canonical_manifest_format();
        let manifest_path = path.join(format.file_name());
        let content = match callisto_model::strict_fs::read_optional(&manifest_path) {
            Ok(Some(content)) => content,
            Ok(None) => continue,
            Err(e) => {
                failures.push((manifest_path, ManifestFailure::Unreadable(e.to_string())));
                continue;
            }
        };
        match callisto_manifests::read_identity(format, &content, &manifest_path) {
            Ok(identity) => parsed.push((ecosystem, content, identity)),
            Err(e) => failures.push((manifest_path, ManifestFailure::Unparseable(e.to_string()))),
        }
    }
    (parsed, failures)
}

/// Git cannot stage a path beneath a symbolic link, and editing a symlinked manifest would replace the link or write
/// outside the repository. Discovery follows links only so that it can name such a package here instead of skipping it.
fn reject_symlinked_package(root: &Path, rel: &Path, manifest_file: &str) -> Result<(), LocateError> {
    let mut current = root.to_path_buf();
    for component in rel.components() {
        current.push(component);
        let metadata = std::fs::symlink_metadata(&current).map_err(|error| LocateError::Walk {
            path: current.clone(),
            message: error.to_string(),
        })?;
        if metadata.file_type().is_symlink() {
            return Err(LocateError::SymlinkedPackage {
                path: rel.to_path_buf(),
            });
        }
    }
    let manifest = current.join(manifest_file);
    let metadata = std::fs::symlink_metadata(&manifest).map_err(|error| LocateError::Walk {
        path: manifest.clone(),
        message: error.to_string(),
    })?;
    if metadata.file_type().is_symlink() {
        return Err(LocateError::SymlinkedPackage {
            path: rel.join(manifest_file),
        });
    }
    Ok(())
}

/// Why a manifest present in a directory could not be turned into an identity.
enum ManifestFailure {
    Unreadable(String),
    Unparseable(String),
}

/// Warning text for a manifest that fails to read or parse but isn't a workspace member (its own
/// ecosystem doesn't admit it, and it shares no directory with an admitted manifest) --
/// tested directly, since stderr output can't be captured from inside discovery.
fn unparseable_manifest_warning(path: &Path, failure: &ManifestFailure) -> String {
    match failure {
        ManifestFailure::Unreadable(message) => {
            format!("warning: failed to read manifest `{}`: {message}", path.display())
        }
        ManifestFailure::Unparseable(message) => {
            format!("warning: failed to parse manifest `{}`: {message}", path.display())
        }
    }
}

fn to_workspace_relative(path: &Path, root: &Path) -> Result<PathBuf, LocateError> {
    if !path.starts_with(root) {
        return Err(LocateError::OutsideWorkspaceRoot {
            path: path.to_path_buf(),
            root: root.to_path_buf(),
        });
    }
    let rel = path
        .strip_prefix(root)
        .expect("the walk only yields paths under its root");
    if rel.as_os_str().is_empty() {
        Ok(PathBuf::from("."))
    } else {
        workspace_relative(rel).map_err(|_e| LocateError::OutsideWorkspaceRoot {
            path: path.to_path_buf(),
            root: root.to_path_buf(),
        })
    }
}

#[cfg(test)]
mod tests;
