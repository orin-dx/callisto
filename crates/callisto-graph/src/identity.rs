use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use callisto_model::{Ecosystem, ManifestRole, NativeName, PackageId};

use crate::error::{ConfigError, GraphError};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default)]
pub struct IdentityIndex {
    pub bare: BTreeMap<String, PackageId>,
    pub prefixed: BTreeMap<(Ecosystem, String), PackageId>,
    pub native: BTreeMap<NativeName, PackageId>,
    /// Keyed by a platform npm manifest's own package name (e.g.
    /// `"@myorg/my-crate-linux-x64-gnu"`) -- distinct from `owner`'s name
    /// when the owning package's primary identity comes from a
    /// higher-priority ecosystem sharing the same directory (a Cargo+npm
    /// dual project: platform manifests belong to the owning
    /// `Package`, they are never independently-registered `Package`s of
    /// their own). The `ManifestRole::Platform` is carried alongside so
    /// `GroupTable::resolve` doesn't need a second disk read to recover it.
    pub platform: BTreeMap<String, (PackageId, PathBuf, ManifestRole)>,
    /// `native` and `platform` seen from the package that owns each name, so a lookup by package does not scan every
    /// name. Built by the first such lookup and rebuilt when either map has changed size since.
    by_package: ByPackageCache,
}

/// The by-package view behind a lock, so the index stays shareable between threads. A clone starts empty.
#[derive(Debug, Default)]
struct ByPackageCache(std::sync::Mutex<Option<ByPackage>>);

impl Clone for ByPackageCache {
    fn clone(&self) -> Self {
        ByPackageCache::default()
    }
}

#[derive(Debug, Default)]
struct ByPackage {
    sizes: (usize, usize),
    native: HashMap<PackageId, Vec<NativeName>>,
    platform: HashMap<PackageId, Vec<String>>,
}

impl IdentityIndex {
    /// Runs `lookup` on the by-package view of `native` and `platform`, building it first when it is missing or stale.
    fn by_package<T>(&self, lookup: impl FnOnce(&ByPackage) -> T) -> T {
        let sizes = (self.native.len(), self.platform.len());
        let mut cached = self
            .by_package
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cached.as_ref().is_some_and(|known| known.sizes != sizes) {
            *cached = None;
        }
        let view = cached.get_or_insert_with(|| {
            let mut view = ByPackage {
                sizes,
                ..ByPackage::default()
            };
            for (name, id) in &self.native {
                view.native.entry(id.clone()).or_default().push(name.clone());
            }
            for (name, (owner, _, _)) in &self.platform {
                view.platform.entry(owner.clone()).or_default().push(name.clone());
            }
            view
        });
        lookup(view)
    }

    /// The one selector resolver: resolves a user- or config-typed package
    /// selector (`eco/name` or a bare name; the colon form is `E316`) against registered
    /// native manifest names.
    ///
    /// A qualified selector is a `(ecosystem, native name)` lookup under that registry's name equivalence: no
    /// match is `E102` ([`GraphError::UnknownPackage`]), regardless of what a
    /// different ecosystem calls itself. A bare selector searches every
    /// ecosystem's native names: no match is `E102`; more than one distinct
    /// package answering to that name in different ecosystems is `E103`
    /// ([`GraphError::AmbiguousName`]). Resolving by any registered native
    /// name -- not just a package's primary/display name -- is what lets a
    /// dual-manifest package be named by either of its manifests' names.
    pub fn resolve(&self, selector: &str) -> Result<PackageId, GraphError> {
        ConfigError::reject_colon_form(selector, "package selector")?;
        let id = PackageId::parse(selector).unwrap_or_else(|_| PackageId::Bare(selector.to_string()));
        self.resolve_id(&id)
    }

    /// [`Self::resolve`] for an already-parsed selector.
    pub fn resolve_id(&self, id: &PackageId) -> Result<PackageId, GraphError> {
        match id {
            PackageId::Prefixed { ecosystem, name } => self
                .native
                .get(&NativeName::new(*ecosystem, name))
                .cloned()
                .ok_or_else(|| GraphError::unknown_package(id.clone(), self.native_ids())),
            PackageId::Bare(name) => {
                let candidates = self.named(name);
                match candidates.len() {
                    0 => Err(GraphError::unknown_package(id.clone(), self.native_ids())),
                    1 => Ok(candidates.into_iter().next().expect("len checked above")),
                    _ => Err(GraphError::AmbiguousName {
                        name: name.clone(),
                        candidates: candidates.into_iter().collect(),
                    }),
                }
            }
        }
    }

    /// Every package with a manifest natively called `name`, in any ecosystem.
    pub fn named(&self, name: &str) -> BTreeSet<PackageId> {
        self.native
            .iter()
            .filter(|(native, _)| native.as_str() == name)
            .map(|(_, registered)| registered.clone())
            .collect()
    }

    /// True when `selector` (an ecosystem-qualified or bare configured
    /// package identity, e.g. from `[[release.artifact]]` or
    /// `product-package`) resolves to `candidate`.
    ///
    /// The single replacement for the `selector.matches(&candidate) &&
    /// selector.ecosystem() == Some(candidate_ecosystem)` guard that was
    /// hand-rolled at every config-selector call site: `PackageId::matches`
    /// alone treats a bare id as an ecosystem wildcard, so a qualified
    /// selector for one ecosystem's package would otherwise match a
    /// same-named package in another.
    pub fn identifies(&self, selector: &PackageId, candidate: &PackageId) -> bool {
        self.resolve_id(selector).is_ok_and(|resolved| &resolved == candidate)
    }

    /// Resolves within the declaring ecosystem, using PEP 503 equivalence for Python.
    /// Ambiguous Python names and cross-ecosystem candidates produce a warning and no match.
    pub fn resolve_native_with_fallback<'a>(
        &'a self,
        eco: Ecosystem,
        name: &str,
        diagnostics: &mut Vec<callisto_model::Diagnostic>,
    ) -> Option<&'a PackageId> {
        if let Some(id) = self.native_in_ecosystem(eco, name) {
            return Some(id);
        }

        // Cross-ecosystem fallback: keep each candidate's own native name, since a dual-manifest package's manifests can differ.
        let mut candidates: Vec<(Ecosystem, &str, &PackageId)> = self
            .native
            .iter()
            .filter(|(native, _)| native.ecosystem() != eco && native.as_str() == name)
            .map(|(native, id)| (native.ecosystem(), native.as_str(), id))
            .collect();
        candidates.dedup_by(|a, b| a.2 == b.2);

        match candidates.len() {
            0 => None,
            _ => {
                let candidate_names: Vec<String> = candidates
                    .iter()
                    .map(|(e, n, _)| format!("{}/{n}", e.prefix()))
                    .collect();
                diagnostics.push(callisto_model::Diagnostic {
                    code: callisto_model::DiagnosticCode::UnknownPackage,
                    severity: callisto_model::DiagnosticSeverity::Warning,
                    // No prefix advice: a dependency field cannot carry `eco:name`, so only renaming resolves it.
                    message: format!(
                        "dependency name `{name}` is ambiguous across ecosystems: {}",
                        candidate_names.join(", "),
                    ),
                    package: None,
                    path: None,
                    escalated_by: None,
                    governed_by: None,
                });
                None
            }
        }
    }

    fn native_in_ecosystem(&self, eco: Ecosystem, name: &str) -> Option<&PackageId> {
        self.native.get(&NativeName::new(eco, name))
    }

    pub fn native_name(&self, id: &PackageId, eco: Ecosystem) -> Option<&str> {
        let keys = self.by_package(|view| view.native.get(id).cloned().unwrap_or_default());
        keys.iter()
            .filter(|key| key.ecosystem() == eco)
            .find_map(|key| self.native.get_key_value(key))
            .map(|(name, _)| name.as_str())
    }

    /// For an ecosystem-qualified `eco/name` that no package has under that native name, the `eco/native` of the one
    /// package that is called `name` in another ecosystem (or by its directory) and has a manifest in `eco`. A dual
    /// package's npm side is often named differently from its Cargo side, so `npm/michi-node` is easy to write for
    /// `npm/@orin-dx/michi`.
    pub fn suggest_native(&self, qualified: &str) -> Option<String> {
        let (prefix, name) = qualified.split_once('/')?;
        let ecosystem = Ecosystem::from_prefix(prefix)?;
        if self.native.contains_key(&NativeName::new(ecosystem, name)) {
            return None;
        }
        let mut candidates = self
            .native
            .iter()
            .filter(|(native, owner)| {
                native.ecosystem() == ecosystem && native.as_str() != name && owner.name() == name
            })
            .map(|(native, _)| format!("{prefix}/{}", native.as_str()));
        let first = candidates.next()?;
        candidates.next().is_none().then_some(first)
    }

    /// Every registered native name as an ecosystem-qualified id, the names a selector can spell.
    fn native_ids(&self) -> impl Iterator<Item = PackageId> + '_ {
        self.native.keys().map(|native| PackageId::Prefixed {
            ecosystem: native.ecosystem(),
            name: native.as_str().to_owned(),
        })
    }

    pub fn native_names(&self, id: &PackageId) -> impl Iterator<Item = (Ecosystem, &str)> + use<'_> {
        let keys = self.by_package(|view| view.native.get(id).cloned().unwrap_or_default());
        let results: Vec<(Ecosystem, &str)> = keys
            .iter()
            .filter_map(|key| self.native.get_key_value(key))
            .map(|(native, _)| (native.ecosystem(), native.as_str()))
            .collect();
        results.into_iter()
    }

    /// The platform manifests attached to `owner` from their own
    /// directories, as (npm name, manifest path). Excludes a co-located platform
    /// manifest that is also one of `owner`'s canonical manifests.
    pub fn attached_platforms<'a>(
        &'a self,
        owner: &'a callisto_model::Package,
    ) -> impl Iterator<Item = (&'a str, &'a Path)> + 'a {
        self.platforms_of(&owner.id)
            .filter(|(_, path)| !owner.canonical_manifests().any(|m| m.path == *path))
    }

    pub fn platforms_of(&self, owner: &PackageId) -> impl Iterator<Item = (&str, &Path)> + use<'_> {
        let names = self.by_package(|view| view.platform.get(owner).cloned().unwrap_or_default());
        let results: Vec<(&str, &Path)> = names
            .iter()
            .filter_map(|name| self.platform.get_key_value(name))
            .map(|(name, (_, path, _))| (name.as_str(), path.as_path()))
            .collect();
        results.into_iter()
    }
}
