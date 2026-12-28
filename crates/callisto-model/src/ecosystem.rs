use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{ManifestFormat, NpmAccess, RegistryKey, Version, VersionGrammar};

/// Ecosystem supported by callisto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Ecosystem {
    Cargo,
    Npm,
    Pypi,
}

impl Ecosystem {
    /// Precedence when one directory declares several canonical manifests: Cargo, then npm, then PyPI.
    pub fn primary_priority(self) -> u8 {
        match self {
            Ecosystem::Cargo => 0,
            Ecosystem::Npm => 1,
            Ecosystem::Pypi => 2,
        }
    }

    /// Every ecosystem, each with one canonical manifest format carrying a package's name and version.
    pub const CANONICAL: [Ecosystem; 3] = [Ecosystem::Cargo, Ecosystem::Npm, Ecosystem::Pypi];

    /// The manifest format that carries this ecosystem's package identity (name and version).
    pub const fn canonical_manifest_format(&self) -> ManifestFormat {
        match self {
            Ecosystem::Cargo => ManifestFormat::CargoToml,
            Ecosystem::Npm => ManifestFormat::PackageJson,
            Ecosystem::Pypi => ManifestFormat::PyprojectToml,
        }
    }

    pub fn prefix(&self) -> &'static str {
        match self {
            Ecosystem::Cargo => "cargo",
            Ecosystem::Npm => "npm",
            Ecosystem::Pypi => "pypi",
        }
    }

    pub fn from_prefix(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "cargo" => Some(Ecosystem::Cargo),
            "npm" => Some(Ecosystem::Npm),
            "pypi" => Some(Ecosystem::Pypi),
            _ => None,
        }
    }

    pub fn version_grammar(&self) -> VersionGrammar {
        match self {
            Ecosystem::Cargo | Ecosystem::Npm => VersionGrammar::SemVer,
            Ecosystem::Pypi => VersionGrammar::Pep440,
        }
    }
}

/// Target registry or release location.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PublishTarget {
    CratesIo,
    /// A `[registries]` entry of `kind = "cargo"`, named in `publish-to`; cargo resolves its URL.
    CargoRegistry {
        name: RegistryKey,
    },
    Npm {
        registry: Option<String>,
        /// The operator's explicit `publishConfig.access` from `package.json`,
        /// if set. `None` means npm's `publishConfig.access` was absent --
        /// distinct from an explicit `"public"`, which a bare bool couldn't
        /// represent (both collapsed to `false`, silently dropping an
        /// unscoped package's explicit `"public"` setting). When `Some`,
        /// release planning passes the corresponding `--access` flag rather
        /// than falling back to the `@scope/name`-implies-public heuristic.
        access: Option<NpmAccess>,
    },
    Pypi {
        index: Option<String>,
    },
    GitHubRelease,
    None,
}

impl PublishTarget {
    pub fn registry_key(&self) -> Option<RegistryKey> {
        match self {
            PublishTarget::CratesIo => Some(RegistryKey(RegistryKey::CRATES_IO.to_string())),
            PublishTarget::CargoRegistry { name } => Some(name.clone()),
            PublishTarget::Npm { .. } => Some(RegistryKey(RegistryKey::NPM.to_string())),
            PublishTarget::Pypi { .. } => Some(RegistryKey(RegistryKey::PYPI.to_string())),
            PublishTarget::GitHubRelease | PublishTarget::None => None,
        }
    }

    pub fn ecosystem(&self) -> Option<Ecosystem> {
        match self {
            PublishTarget::CratesIo | PublishTarget::CargoRegistry { .. } => Some(Ecosystem::Cargo),
            PublishTarget::Npm { .. } => Some(Ecosystem::Npm),
            PublishTarget::Pypi { .. } => Some(Ecosystem::Pypi),
            PublishTarget::GitHubRelease | PublishTarget::None => None,
        }
    }

    /// The `publish-to` config string this variant parses from, mirroring
    /// `parse_publish_target` in `callisto_graph::config::resolve`. Used to
    /// name the mismatched target in diagnostics/errors without leaking the
    /// `Debug` representation of the variant's payload, and doubles as the
    /// semantic-fingerprint "kind" string (`target_fingerprint` in
    /// `callisto_graph::commands::release`) since both need the exact same
    /// stable, variant-identifying string.
    pub fn config_str(&self) -> &str {
        match self {
            PublishTarget::CratesIo => "crates-io",
            PublishTarget::CargoRegistry { name } => name.as_str(),
            PublishTarget::Npm { .. } => "npm",
            PublishTarget::Pypi { .. } => "pypi",
            PublishTarget::GitHubRelease => "github-release",
            PublishTarget::None => "none",
        }
    }

    /// The operator's explicit registry/index override carried by this
    /// variant's payload, if any -- `Npm.registry` and `Pypi.index` are "the
    /// same field" for this purpose. `CratesIo`, `GitHubRelease`, and `None`
    /// carry no such override.
    pub fn registry_override(&self) -> Option<&str> {
        match self {
            PublishTarget::Npm { registry, .. } => registry.as_deref(),
            PublishTarget::Pypi { index } => index.as_deref(),
            PublishTarget::CratesIo
            | PublishTarget::CargoRegistry { .. }
            | PublishTarget::GitHubRelease
            | PublishTarget::None => None,
        }
    }

    /// Fills gaps left by a `[[package]]` `publish-to`
    /// override with the manifest-derived target for the same ecosystem --
    /// e.g. npm's `publishConfig.access`/`registry`, which an override
    /// naming only `"npm"` doesn't itself specify. Fields the override
    /// *does* set are never touched: config wins when explicit, the
    /// manifest only fills what the override left blank. `Pypi.index` has no
    /// manifest reader populating it yet, so there is nothing to fill in for it today.
    pub fn merge_manifest_gaps(self, manifest_derived: &PublishTarget) -> PublishTarget {
        match (self, manifest_derived) {
            (
                PublishTarget::Npm { registry, access },
                PublishTarget::Npm {
                    registry: manifest_registry,
                    access: manifest_access,
                },
            ) => PublishTarget::Npm {
                registry: registry.or_else(|| manifest_registry.clone()),
                access: access.or(*manifest_access),
            },
            (target, _) => target,
        }
    }
}

/// PEP 503 / PEP 427 style Python package-name normalization: lowercase,
/// then collapse any run of hyphens, dots, or underscores into a single
/// underscore. This makes name-equality comparisons and wheel-filename
/// construction agree that "my-package", "my_package", "my.package", and
/// "My--Package" all refer to the same PyPI distribution -- PEP 503's own
/// canonicalization rule (`re.sub(r"[-_.]+", "-", name).lower()`), joined
/// with `_` to match PEP 427's wheel-filename escaping instead of PEP
/// 503's own `-` (the join character doesn't affect equality comparisons,
/// only which convention a caller building a filename needs).
pub fn normalize_pypi_package_name(name: &str) -> String {
    pypi_name_parts(name).join("_")
}

/// The PEP 503 normalized project name: the same equivalence, joined with
/// hyphens, which is the form PyPI's own URLs use.
pub fn normalize_pypi_project_name(name: &str) -> String {
    pypi_name_parts(name).join("-")
}

/// The name and version of a wheel or sdist filename; an sdist's last `-` splits them, as a version has no hyphen.
pub fn pypi_dist_filename_parts(filename: &str) -> Option<(&str, &str)> {
    if let Some(stem) = filename.strip_suffix(".whl") {
        let mut segments = stem.split('-');
        return Some((segments.next()?, segments.next()?));
    }
    [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.Z", ".zip"]
        .into_iter()
        .find_map(|ext| filename.strip_suffix(ext))
        .and_then(|stem| stem.rsplit_once('-'))
}

pub fn is_pypi_wheel(filename: &str) -> bool {
    filename.ends_with(".whl")
}

pub fn is_pypi_sdist(filename: &str) -> bool {
    filename.ends_with(".tar.gz")
}

/// Whether `filename` is a wheel or sdist of `package_name` at exactly `version`.
pub fn pypi_dist_belongs_to(filename: &str, package_name: &str, version: &Version) -> bool {
    pypi_dist_filename_parts(filename).is_some_and(|(name, candidate)| {
        normalize_pypi_project_name(name) == normalize_pypi_project_name(package_name)
            && Version::parse(candidate, version.grammar())
                .is_ok_and(|candidate| candidate.compare(version) == Ok(std::cmp::Ordering::Equal))
    })
}

/// The file a packed tarball of `package_name` at `version` is staged under, unique per package. npm names the file
/// with the scope's `@` dropped and its `/` a `-`, which makes `@acme/lib` and `acme-lib` one name, so a scoped
/// package carries a digest of its full name.
pub fn npm_tarball_filename(package_name: &str, version: &Version) -> String {
    let flat = package_name.trim_start_matches('@').replace('/', "-");
    if package_name.starts_with('@') {
        let digest = crate::ArtifactDigest::from_bytes(package_name.as_bytes());
        format!("{flat}-{}-{}.tgz", &digest.as_str()[..12], version.render())
    } else {
        format!("{flat}-{}.tgz", version.render())
    }
}

fn pypi_name_parts(name: &str) -> Vec<String> {
    name.to_lowercase()
        .split(['-', '.', '_'])
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Trigger mechanism for generating releases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseTrigger {
    #[default]
    Changeset,
    Auto,
}

#[cfg(test)]
mod tests;
