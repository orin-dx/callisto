//! Which package owned a shared name at an earlier commit, judged by the manifests that commit contained.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use callisto_manifests::read_identity;
use callisto_model::vcs::{GitAccess, Pathspec};
use callisto_model::{Ecosystem, ManifestFormat, Package};

use crate::commands::git_batch::{batch_blobs, BatchBlob};
use crate::error::GraphError;
use crate::resolver::DependencyResolver;
use crate::IdentityIndex;

/// The ecosystems with a manifest declaring a name at a revision, for every (revision, name) already read, and the
/// manifest texts read so far.
pub(crate) struct Rosters {
    declaring: HashMap<(String, String), BTreeSet<Ecosystem>>,
    texts: HashMap<(String, PathBuf), Option<String>>,
    /// Searched together at each revision; only names a package carries, so a stray `pre.json` key is never searched.
    names: Vec<String>,
    /// Read together at the first read of each revision.
    manifests: Vec<PathBuf>,
    /// Revisions whose batch read failed, read one file at a time from then on rather than retried for every lookup.
    unbatched: HashSet<String>,
}

impl Rosters {
    /// Lookups over `graph`'s history that search every name its packages carry at a revision together, and read
    /// every package's first manifest path at a revision together.
    pub(crate) fn new<D: DependencyResolver>(graph: &D, identity: &IdentityIndex) -> Self {
        let mut names = BTreeSet::new();
        let mut manifests = Vec::new();
        for pkg in graph.packages() {
            manifests.extend(pkg.canonical_manifests().next().map(|manifest| manifest.path.clone()));
            names.insert(pkg.id.name().to_owned());
            names.extend(identity.native_names(&pkg.id).map(|(_, name)| name.to_owned()));
        }
        Self {
            declaring: HashMap::new(),
            texts: HashMap::new(),
            names: names.into_iter().collect(),
            manifests,
            unbatched: HashSet::new(),
        }
    }

    /// Reads every `(rev, path)` not read yet in one `git cat-file --batch`, so the lookups that follow cost no process.
    ///
    /// A failed batch is not an error: the lookups at its revisions then read one at a time, as they always could.
    pub(crate) fn prefetch(&mut self, git: &GitAccess<'_>, wanted: &[(String, PathBuf)]) {
        let missing: Vec<&(String, PathBuf)> = wanted
            .iter()
            .filter(|key| !self.texts.contains_key(*key) && !self.unbatched.contains(&key.0))
            .collect();
        let objects: Vec<String> = missing
            .iter()
            .map(|(rev, path)| format!("{rev}:./{}", path.display()))
            .collect();
        // One non-UTF-8 or non-blob object fails the whole batch; reporting it per object needs raw-byte stdout.
        let Ok(blobs) = batch_blobs(git, &objects) else {
            self.unbatched.extend(missing.into_iter().map(|(rev, _)| rev.clone()));
            return;
        };
        for (key, blob) in missing.into_iter().zip(blobs) {
            let text = match blob {
                BatchBlob::Blob(text) => Some(text),
                BatchBlob::Missing => None,
            };
            self.texts.insert(key.clone(), text);
        }
    }

    fn manifest_text(&mut self, git: &GitAccess<'_>, rev: &str, path: &Path) -> Result<Option<String>, GraphError> {
        let key = (rev.to_owned(), path.to_path_buf());
        if !self.texts.contains_key(&key) {
            let mut wanted: Vec<(String, PathBuf)> = self
                .manifests
                .iter()
                .map(|manifest| (rev.to_owned(), manifest.clone()))
                .collect();
            wanted.push(key.clone());
            self.prefetch(git, &wanted);
        }
        if let Some(known) = self.texts.get(&key) {
            return Ok(known.clone());
        }
        let text = git.read_at(rev, path)?;
        self.texts.insert(key, text.clone());
        Ok(text)
    }

    fn declaring_at(&mut self, git: &GitAccess<'_>, rev: &str, name: &str) -> Result<BTreeSet<Ecosystem>, GraphError> {
        let key = (rev.to_owned(), name.to_owned());
        if let Some(known) = self.declaring.get(&key) {
            return Ok(known.clone());
        }
        let mut names: Vec<String> = self
            .names
            .iter()
            .filter(|known| !self.declaring.contains_key(&(rev.to_owned(), (*known).clone())))
            .cloned()
            .collect();
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
        self.search(git, rev, &names)?;
        Ok(self.declaring.get(&key).cloned().unwrap_or_default())
    }

    /// Records which ecosystems' manifests declare each of `names` at `rev`, the spelling a default tag carries, from
    /// one search of that revision and one read of the manifests mentioning any of them.
    fn search(&mut self, git: &GitAccess<'_>, rev: &str, names: &[String]) -> Result<(), GraphError> {
        let needles: Vec<&str> = names.iter().map(String::as_str).collect();
        let pathspecs = MANIFESTS.map(|(_, _, file_name)| Pathspec::named_anywhere(file_name));
        let paths = git.files_containing_at(rev, &needles, &pathspecs)?;
        let wanted: Vec<(String, PathBuf)> = paths.iter().map(|path| (rev.to_owned(), path.clone())).collect();
        self.prefetch(git, &wanted);
        let mut declaring: HashMap<&str, BTreeSet<Ecosystem>> =
            needles.iter().map(|name| (*name, BTreeSet::new())).collect();
        for path in &paths {
            let file_name = path.file_name().and_then(|name| name.to_str());
            let Some((ecosystem, format, _)) = MANIFESTS.iter().find(|(_, _, manifest)| file_name == Some(*manifest))
            else {
                continue;
            };
            let Some(text) = self.manifest_text(git, rev, path)? else {
                continue;
            };
            // A manifest that was broken at `rev` simply names nobody.
            let declared = read_identity(*format, &text, path)
                .ok()
                .and_then(|identity| identity.name);
            // Only a name the text spells counts, as if it alone were searched, so other names cannot change the answer.
            let spelled = |name: &str| text.to_ascii_lowercase().contains(&name.to_ascii_lowercase());
            if let Some(found) = declared
                .filter(|declared| spelled(declared))
                .and_then(|declared| declaring.get_mut(declared.as_str()))
            {
                found.insert(*ecosystem);
            }
        }
        for (name, found) in declaring {
            self.declaring.insert((rev.to_owned(), name.to_owned()), found);
        }
        Ok(())
    }
}

const MANIFESTS: [(Ecosystem, ManifestFormat, &str); 3] = [
    (Ecosystem::Cargo, ManifestFormat::CargoToml, "Cargo.toml"),
    (Ecosystem::Npm, ManifestFormat::PackageJson, "package.json"),
    (Ecosystem::Pypi, ManifestFormat::PyprojectToml, "pyproject.toml"),
];

/// Whether `pkg`'s current first manifest held a manifest declaring `name` at `rev`.
fn first_manifest_declares_at(
    git: &GitAccess<'_>,
    rev: &str,
    pkg: &Package,
    name: &str,
    rosters: &mut Rosters,
) -> Result<bool, GraphError> {
    let Some(manifest) = pkg.canonical_manifests().next() else {
        return Ok(false);
    };
    let path = Path::new(&manifest.path);
    let Some(text) = rosters.manifest_text(git, rev, path)? else {
        return Ok(false);
    };
    // A manifest that was broken at `rev` simply names nobody.
    let declared = read_identity(manifest.format, &text, path)
        .ok()
        .and_then(|identity| identity.name);
    Ok(declared.as_deref() == Some(name))
}

/// The one package among `candidates` that owned the bare name `name` at `rev`, if exactly one did.
///
/// A candidate whose current first manifest path held a manifest declaring `name` at `rev` owns it. When none does,
/// the package moved or changed its primary manifest, so ownership is whichever package has a manifest named `name`
/// today in an ecosystem where `rev` also held a manifest named `name`.
pub(crate) fn sole_owner_at<'p>(
    git: &GitAccess<'_>,
    rev: &str,
    name: &str,
    candidates: &[&'p Package],
    identity: &IdentityIndex,
    rosters: &mut Rosters,
) -> Result<Option<&'p Package>, GraphError> {
    let mut owner = None;
    for pkg in candidates {
        if first_manifest_declares_at(git, rev, pkg, name, rosters)? {
            if owner.is_some() {
                return Ok(None);
            }
            owner = Some(*pkg);
        }
    }
    if owner.is_some() {
        return Ok(owner);
    }
    let declaring = rosters.declaring_at(git, rev, name)?;
    let mut holders = candidates.iter().filter(|pkg| {
        declaring.iter().any(|ecosystem| {
            identity
                .native_name(&pkg.id, *ecosystem)
                .is_some_and(|native| native == name)
        })
    });
    let first = holders.next();
    Ok(if holders.next().is_some() { None } else { first.copied() })
}

/// Whether `pkg` can be the package that held the bare name `name` at `rev`.
///
/// False only on evidence of another owner: `rev` held a manifest named `name`, but not in any ecosystem where `pkg`
/// is named `name` today. A revision with no manifest named `name` is no evidence either way.
pub(crate) fn may_have_held_name_at(
    git: &GitAccess<'_>,
    rev: &str,
    name: &str,
    pkg: &Package,
    identity: &IdentityIndex,
    rosters: &mut Rosters,
) -> Result<bool, GraphError> {
    if first_manifest_declares_at(git, rev, pkg, name, rosters)? {
        return Ok(true);
    }
    let declaring = rosters.declaring_at(git, rev, name)?;
    if declaring.is_empty() {
        return Ok(true);
    }
    Ok(declaring.iter().any(|ecosystem| {
        identity
            .native_name(&pkg.id, *ecosystem)
            .is_some_and(|native| native == name)
    }))
}

#[cfg(test)]
mod tests;
