use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Ecosystem, GrammarMismatch, PackageId, Version, VersionReq};

/// Dependency kind (section in manifest).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DepKind {
    Runtime,
    Dev,
    Peer,
    Optional,
    Build,
}

/// Dependency specification requirement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DepSpec {
    Exact(Version),
    Range(VersionReq, String),
    Workspace(WorkspaceKind),
    WorkspaceProtocol(WorkspaceSpec),
    Catalog(Option<String>),
    CargoBare(Version),
    Opaque(String),
}

impl DepSpec {
    pub fn render(&self) -> String {
        match self {
            DepSpec::Exact(v) => v.render().to_string(),
            DepSpec::Range(_, raw) => raw.clone(),
            DepSpec::Workspace(kind) => match kind {
                WorkspaceKind::Pnpm | WorkspaceKind::Yarn | WorkspaceKind::Npm => "workspace:*".to_string(),
            },
            DepSpec::WorkspaceProtocol(spec) => format!("workspace:{}", spec.suffix),
            DepSpec::Catalog(opt) => match opt {
                Some(name) => format!("catalog:{name}"),
                None => "catalog:".to_string(),
            },
            DepSpec::CargoBare(v) => v.render().to_string(),
            DepSpec::Opaque(raw) => raw.clone(),
        }
    }
}

/// Ecosystem workspace protocol type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceKind {
    Pnpm,
    Yarn,
    Npm,
}

/// Retains the protocol spelling; aliases name a distribution and relative paths name a directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSpec {
    pub kind: WorkspaceKind,
    pub suffix: String,
}

impl WorkspaceSpec {
    pub fn alias(&self) -> Option<&str> {
        if self.relative_path().is_some() {
            return None;
        }
        self.suffix
            .rsplit_once('@')
            .and_then(|(name, _)| (!name.is_empty() && !name.contains([':', ' ', '\\'])).then_some(name))
    }

    /// Bind this directory relative to the declaring manifest to an admitted npm member.
    pub fn relative_path(&self) -> Option<&str> {
        (self.suffix.starts_with("../") || self.suffix.starts_with("./")).then_some(self.suffix.as_str())
    }

    pub fn range(&self) -> Option<&str> {
        self.written_range()
            .filter(|range| !matches!(*range, "" | "*" | "^" | "~"))
    }

    fn written_range(&self) -> Option<&str> {
        if self.relative_path().is_some() {
            return None;
        }
        if self.alias().is_some() {
            return self.suffix.rsplit_once('@').map(|(_, range)| range);
        }
        Some(self.suffix.as_str())
    }

    /// The range pnpm publishes for a shorthand: `*` pins `current`, `^` and `~` prefix it.
    pub fn published(&self, current: &Version) -> Self {
        let range = match self.written_range() {
            Some("*") => current.render().to_string(),
            Some(op @ ("^" | "~")) => format!("{op}{}", current.render()),
            _ => return self.clone(),
        };
        self.with_range(&range)
    }

    /// Coverage assumes the workspace target has already been resolved locally.
    pub fn coverage(&self, version: &Version) -> Result<Coverage, GrammarMismatch> {
        let Some(range) = self.range() else {
            return Ok(Coverage::Covers);
        };
        let Some(requirements) = range
            .split("||")
            .map(|arm| Self::parse_range_arm(arm.trim()))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(Coverage::Unknown);
        };
        for requirement in requirements {
            if requirement.matches(version)? {
                return Ok(Coverage::Covers);
            }
        }
        Ok(Coverage::DoesNotCover)
    }

    fn parse_range_arm(range: &str) -> Option<VersionReq> {
        if range.is_empty() {
            return None;
        }
        VersionReq::parse(range, Ecosystem::Npm).ok()
    }

    pub fn with_range(&self, range: &str) -> Self {
        let suffix = match self.alias() {
            Some(target) => format!("{target}@{range}"),
            None => range.to_string(),
        };
        Self {
            kind: self.kind,
            suffix,
        }
    }
}

/// Evaluation of whether a version specification covers a candidate version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Coverage {
    Covers,
    DoesNotCover,
    Unknown,
}

/// The Python table holding a declaration.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum DepContainer {
    /// The `[project].dependencies` array.
    ProjectDependencies,
    /// The array of one extra in `[project.optional-dependencies]`, by key.
    Extra(String),
    /// The `[tool.poetry.dependencies]` table.
    PoetryDependencies,
}

/// Where one dependency declaration lives; a position is valid for one plan-then-apply run only.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum DepLocator {
    /// One site per name and kind: npm, and a Cargo declaration inherited from the workspace.
    #[default]
    Unspecified,
    /// A Cargo declaration in `section`, under `[target.<cfg>.*]` when `target` is set.
    #[non_exhaustive]
    Cargo { section: DepKind, target: Option<String> },
    /// A Python declaration in `container`, at `position` when that is an array.
    #[non_exhaustive]
    Python {
        container: DepContainer,
        position: Option<usize>,
    },
}

impl DepLocator {
    /// A Cargo declaration in `section`, under `[target.<cfg>.*]` when `target` is set.
    pub fn cargo(section: DepKind, target: Option<String>) -> Self {
        Self::Cargo { section, target }
    }

    /// A Python declaration in `container`, at `position` when that is an array.
    pub fn python(container: DepContainer, position: Option<usize>) -> Self {
        Self::Python { container, position }
    }
}

/// Dependency entry read directly from a manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyEntry {
    /// Declared key or spelling used when editing the manifest.
    pub name: String,
    /// Native package name used to resolve the dependency's owner.
    pub package_name: String,
    pub kind: DepKind,
    pub spec: DepSpec,
    pub inherited: bool,
    /// The table this declaration lives in.
    pub locator: DepLocator,
}

/// Resolved dependency edge between two packages in the workspace graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepEdge {
    pub from: PackageId,
    pub to: PackageId,
    /// Declared key or spelling retained from the source manifest.
    pub name: String,
    pub kind: DepKind,
    pub spec: DepSpec,
    pub from_manifest: PathBuf,
    pub inherited: bool,
    /// The table of the member manifest this declaration lives in, even when `from_manifest` is the workspace root.
    pub locator: DepLocator,
}

#[cfg(test)]
mod tests;
