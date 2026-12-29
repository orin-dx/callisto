use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use callisto_model::release::{is_safe_artifact_component, validated_registry_key};
use callisto_model::{
    ConfigKey, Ecosystem, GitHubRepository, NativeName, PackageId, PublishTarget, RegistryKey, ReleaseTrigger,
    Severity, TagTemplate,
};

use crate::changelog::ChangelogLayout;
use crate::config::groups::{GroupTable, RawGroupTable};
use crate::config::pattern::PackageMatch;
use crate::config::raw::{RawConfig, RawProductReleaseConfig};
use crate::error::ConfigError;

#[derive(Clone, Debug)]
pub struct ResolvedConfig {
    pub root: PathBuf,
    pub changesets_dir: PathBuf,
    pub cascade: CascadeConfig,
    pub validation: ValidationConfig,
    pub changelog_layout: ChangelogLayout,
    /// `[changelog] repository`: the GitHub repository changelog links point at instead of `origin`'s.
    pub changelog_repository: Option<GitHubRepository>,
    pub product_release: Option<ProductReleaseConfig>,
    pub registries: BTreeMap<RegistryKey, RegistryConfig>,
    /// Per-package override rules from `[[package]]` blocks, in TOML declaration order. Every rule is
    /// ecosystem-qualified (see `resolve_package_config` for which one applies to a package).
    pub packages: Vec<(PackageMatch, PackageConfig)>,
    pub groups: GroupTable,
    /// Raw group declarations from `callisto.toml`, kept so that
    /// `Workspace::load` can call `GroupTable::resolve` once the
    /// `IdentityIndex` is available after `ManifestWalkResolver::build`.
    pub(crate) raw_groups: RawGroupTable,
    provenance: BTreeMap<ConfigKey, ConfigProvenance>,
}

/// Credential-free declaration of the one product that owns GitHub binary
/// assets. The operation builder supplies the immutable attestation policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductReleaseConfig {
    pub package: PackageId,
    pub artifacts: Vec<ProductArtifactConfig>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigProvenance {
    Default,
    Explicit,
}

impl ResolvedConfig {
    pub fn provenance(&self, key: &ConfigKey) -> ConfigProvenance {
        self.provenance.get(key).copied().unwrap_or(ConfigProvenance::Default)
    }

    /// The workspace-relative path to `pre.json`, inside `[changesets] dir`. The single source of truth for this
    /// path: `pre enter`/`pre exit`, `version`'s read and delete, and `apply_version_plan`'s write all resolve it
    /// through this method rather than re-deriving it.
    pub fn pre_json_path(&self) -> PathBuf {
        self.changesets_dir.join("pre.json")
    }

    /// Where a Changesets v3 pre cycle keeps the changesets an earlier prerelease already applied.
    pub fn pre_archive_dir(&self) -> PathBuf {
        self.changesets_dir.join("pre")
    }

    pub fn rendered_value(&self, key: &ConfigKey) -> Option<String> {
        if key == &ConfigKey::CASCADE_MODE {
            Some(match self.cascade.mode {
                CascadeMode::OutOfRange => "out-of-range".to_string(),
                CascadeMode::Always => "always".to_string(),
            })
        } else if key == &ConfigKey::CASCADE_BUMP_SEVERITY {
            Some(match self.cascade.bump_severity {
                CascadeBumpSeverity::Patch => "patch".to_string(),
                CascadeBumpSeverity::Minor => "minor".to_string(),
            })
        } else if key == &ConfigKey::CASCADE_PEER_ESCALATION {
            Some(self.cascade.peer_escalation.to_string())
        } else if key == &ConfigKey::CASCADE_PRESERVE_NPM_RANGES {
            Some(self.cascade.preserve_npm_ranges.to_string())
        } else if key == &ConfigKey::VALIDATION_ALLOW_EMPTY_CHANGESETS {
            Some(self.validation.allow_empty_changesets.to_string())
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CascadeConfig {
    pub mode: CascadeMode,
    pub bump_severity: CascadeBumpSeverity,
    pub peer_escalation: bool,
    pub preserve_npm_ranges: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CascadeMode {
    OutOfRange,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CascadeBumpSeverity {
    Patch,
    Minor,
}

impl CascadeBumpSeverity {
    pub fn as_severity(self) -> Severity {
        match self {
            CascadeBumpSeverity::Patch => Severity::Patch,
            CascadeBumpSeverity::Minor => Severity::Minor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidationConfig {
    pub allow_empty_changesets: bool,
}

#[derive(Clone, Debug)]
pub struct RegistryConfig {
    pub kind: Ecosystem,
    pub url: Option<String>,
    /// Upload endpoint of a `pypi` registry whose index (`url`) is not also where files are uploaded.
    pub publish_url: Option<String>,
    /// How long a version this run published may take to appear; `None` is the ecosystem's default.
    pub confirm_timeout: Option<std::time::Duration>,
    /// The longest one publish command may run; `None` is the default of 15 minutes.
    pub publish_timeout: Option<std::time::Duration>,
}

/// One declared release artifact. `target` is opaque -- Callisto passes it to
/// whatever builds the bytes and never parses it -- and `asset_name` is the
/// externally stable name the artifact is published under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductArtifactConfig {
    /// The package whose build produces these bytes. Need not be the product.
    pub package: PackageId,
    pub target: String,
    pub asset_name: String,
}

/// Both `product-package` and every `[[release.artifact]] package` must name one
/// ecosystem-qualified identity; one parser so the two cannot drift.
fn parse_qualified_package(value: &str, key: &str) -> Result<PackageId, ConfigError> {
    ConfigError::require_qualified(value, key)?;
    PackageId::parse(value).map_err(|_error| ConfigError::InvalidProductRelease {
        detail: format!("{key} must be an ecosystem-qualified package identity"),
    })
}

/// A `[release] asset-name` template. `{target}` is its only placeholder: one archive holds every binary of the
/// package, and a version in the name would break stable download URLs.
struct AssetNameTemplate(String);

impl AssetNameTemplate {
    fn parse(raw: &str) -> Result<Self, ConfigError> {
        let without_target = raw.replace("{target}", "");
        if without_target.contains(['{', '}']) {
            return Err(ConfigError::InvalidProductRelease {
                detail: format!("asset-name `{raw}` may only use the placeholder {{target}}"),
            });
        }
        Ok(AssetNameTemplate(raw.to_owned()))
    }

    fn expand(&self, target: &str) -> String {
        self.0.replace("{target}", target)
    }
}

fn resolve_product_release(raw: RawProductReleaseConfig) -> Result<ProductReleaseConfig, ConfigError> {
    let package = parse_qualified_package(&raw.product_package, "product-package")?;
    let mut declared: Vec<(PackageId, String, String)> = Vec::new();
    let mut templated = BTreeSet::new();
    match (raw.targets.is_empty(), raw.asset_name.as_deref()) {
        (false, Some(template)) => {
            let template = AssetNameTemplate::parse(template)?;
            for target in &raw.targets {
                templated.insert((package.clone(), target.clone()));
                declared.push((package.clone(), target.clone(), template.expand(target)));
            }
        }
        (true, None) => {}
        (_, _) => {
            return Err(ConfigError::InvalidProductRelease {
                detail: "[release] targets and asset-name must be declared together".to_owned(),
            });
        }
    }
    for entry in &raw.artifact {
        let owner = parse_qualified_package(&entry.package, "[[release.artifact]] package")?;
        if templated.contains(&(owner.clone(), entry.target.clone())) {
            return Err(ConfigError::InvalidProductRelease {
                detail: format!(
                    "target `{}` of `{owner}` is named by [release] targets and by a [[release.artifact]]; declare it once",
                    entry.target
                ),
            });
        }
        declared.push((owner, entry.target.clone(), entry.asset_name.clone()));
    }
    if declared.is_empty() {
        return Err(ConfigError::InvalidProductRelease {
            detail: "a [release] section must declare at least one [[release.artifact]] or [release] targets"
                .to_owned(),
        });
    }
    let mut artifacts = Vec::with_capacity(declared.len());
    let mut seen_assets = BTreeSet::new();
    for (package, target, asset_name) in declared {
        if !is_safe_artifact_component(&target) || !is_safe_artifact_component(&asset_name) {
            return Err(ConfigError::InvalidProductRelease {
                detail: format!(
                    "artifact target `{target}` and asset-name `{asset_name}` must each be a single safe path component"
                ),
            });
        }
        if !seen_assets.insert(asset_name.clone()) {
            return Err(ConfigError::InvalidProductRelease {
                detail: format!("asset-name `{asset_name}` is declared more than once"),
            });
        }
        artifacts.push(ProductArtifactConfig {
            package,
            target,
            asset_name,
        });
    }
    Ok(ProductReleaseConfig { package, artifacts })
}

/// Per-package overrides from a `[[package]]` block in `callisto.toml`.
///
/// Every field is `Option<T>` — `None` means "not specified; use the package's default."
/// Only fields that the user explicitly set in the `[[package]]` block are `Some`.
#[derive(Clone, Debug)]
pub struct PackageConfig {
    pub release_trigger: Option<ReleaseTrigger>,
    pub publish_to: Option<Vec<PublishTarget>>,
    pub tag_template: Option<TagTemplate>,
    /// Consulted for the last tag only after `tag_template` finds none.
    pub previous_tag_templates: Vec<TagTemplate>,
    /// Changelog path relative to the package's own root directory.
    pub changelog: Option<PathBuf>,
    pub pre_major_inference: Option<PreMajorInferencePolicy>,
}

/// Pre-1.0 (`0.y.z`) severity-downgrade policy. A closed 3-state choice --
/// modeled as an enum rather than two independent bools so the type system
/// rules out the unreachable-via-parser 4th combination a `{breaking_to_minor:
/// false, feat_to_patch: true}`-shaped struct literal could otherwise
/// construct.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreMajorInferencePolicy {
    #[default]
    Off,
    /// Downgrades an inferred Major bump to Minor.
    Conservative,
    /// Downgrades an inferred Major bump to Minor, and Minor to Patch.
    ConservativeFeat,
}

/// Registries every workspace has; a `[registries]` entry of the same name configures one.
const PREDECLARED_REGISTRIES: [(&str, Ecosystem); 3] = [
    (RegistryKey::CRATES_IO, Ecosystem::Cargo),
    (RegistryKey::NPM, Ecosystem::Npm),
    (RegistryKey::PYPI, Ecosystem::Pypi),
];

/// A `publish-to` value: `github-release`, `none`, or the name of a registry in `registries`.
pub fn parse_publish_target(s: &str, registries: &BTreeMap<RegistryKey, RegistryConfig>) -> Option<PublishTarget> {
    match s {
        "github-release" => Some(PublishTarget::GitHubRelease),
        "none" => Some(PublishTarget::None),
        name => {
            let key = RegistryKey(name.to_owned());
            match registries.get(&key)?.kind {
                Ecosystem::Cargo if name == RegistryKey::CRATES_IO => Some(PublishTarget::CratesIo),
                Ecosystem::Cargo => Some(PublishTarget::CargoRegistry { name: key }),
                Ecosystem::Npm => (name == RegistryKey::NPM).then_some(PublishTarget::Npm {
                    registry: None,
                    access: None,
                }),
                Ecosystem::Pypi => (name == RegistryKey::PYPI).then_some(PublishTarget::Pypi { index: None }),
            }
        }
    }
}

/// A `[registries]` table name as a registry key, or E325 for a name that cannot be one.
fn configured_registry_key(path: &Path, raw: String) -> Result<RegistryKey, ConfigError> {
    let unknown = |message: String| ConfigError::UnknownField {
        path: path.to_path_buf(),
        message,
    };
    // The spelling before the crates.io key matched `publish-to`.
    if raw == "cratesIo" {
        return Err(unknown(
            "`[registries.cratesIo]` is now `[registries.crates-io]`".to_owned(),
        ));
    }
    if parse_publish_target(&raw, &BTreeMap::new()).is_some() {
        return Err(unknown(format!(
            "`[registries.{raw}]`: `{raw}` is a publish-to word, not a registry; rename it"
        )));
    }
    validated_registry_key(raw.clone()).map_err(|error| {
        unknown(format!(
            "`[registries.{raw}]`: {error}; a registry name is letters, digits, `-` and `_`, and does not start with `-`"
        ))
    })
}

pub fn parse_release_trigger(s: &str) -> Option<ReleaseTrigger> {
    match s {
        "changeset" => Some(ReleaseTrigger::Changeset),
        "auto" => Some(ReleaseTrigger::Auto),
        _ => None,
    }
}

/// A `[[package]]` rule applies to a package when it has a manifest in the rule's ecosystem whose own name is the
/// rule's name.
///
/// `native_names` is the package's name in each ecosystem it has a manifest in. A dual package's names can differ per
/// ecosystem, so `npm/michi-node` does not apply to the package whose npm name is `@orin-dx/michi`, whatever its
/// directory or Cargo name is, which is the same identity a `[[fixed-group]]` member must give.
pub(crate) fn rule_applies(rule_id: &PackageId, native_names: &[(Ecosystem, &str)]) -> bool {
    rule_id.ecosystem().is_some_and(|eco| {
        native_names
            .iter()
            .any(|(ecosystem, name)| NativeName::new(*ecosystem, name) == NativeName::new(eco, rule_id.name()))
    })
}

/// The first exact `[[package]]` rule, in declaration order, that applies to a package; `None` if none does.
pub(crate) fn exact_package_config<'a>(
    native_names: &[(Ecosystem, &str)],
    cfg: &'a ResolvedConfig,
) -> Option<&'a PackageConfig> {
    cfg.packages.iter().find_map(|(rule, pcfg)| match rule {
        PackageMatch::Exact(id) => rule_applies(id, native_names).then_some(pcfg),
        PackageMatch::Glob(_) => None,
    })
}

/// The rule that configures a package: the first exact `[[package]]` rule, else the first glob rule, each in
/// declaration order. Selection is whole-rule; fields are never merged across rules.
pub(crate) fn resolve_package_config<'a>(
    native_names: &[(Ecosystem, &str)],
    cfg: &'a ResolvedConfig,
) -> Option<&'a PackageConfig> {
    exact_package_config(native_names, cfg).or_else(|| {
        cfg.packages.iter().find_map(|(rule, pcfg)| match rule {
            PackageMatch::Glob(pattern) => pattern.matches_native(native_names).then_some(pcfg),
            PackageMatch::Exact(_) => None,
        })
    })
}

pub fn parse_pre_major_policy(s: &str) -> Result<PreMajorInferencePolicy, ConfigError> {
    match s {
        "off" => Ok(PreMajorInferencePolicy::Off),
        "conservative" => Ok(PreMajorInferencePolicy::Conservative),
        "conservative-feat" => Ok(PreMajorInferencePolicy::ConservativeFeat),
        _ => Err(ConfigError::InvalidPreMajorInference { found: s.to_string() }),
    }
}

/// Parses a `[[package]]` block's override fields into a `PackageConfig`.
#[allow(clippy::too_many_arguments)]
fn parse_package_config_fields(
    callisto_toml: &Path,
    error_prefix: &str,
    pattern_display: &str,
    release_trigger: Option<&str>,
    tag_template: Option<&str>,
    previous_tag_templates: Option<&[String]>,
    changelog: Option<&str>,
    pre_major_inference: Option<&str>,
    publish_to: Option<&[String]>,
    registries: &BTreeMap<RegistryKey, RegistryConfig>,
) -> Result<PackageConfig, ConfigError> {
    let release_trigger = release_trigger
        .map(|value| {
            parse_release_trigger(value).ok_or_else(|| ConfigError::InvalidReleaseTrigger {
                path: callisto_toml.to_path_buf(),
                location: format!("{error_prefix} release-trigger"),
                value: value.to_owned(),
            })
        })
        .transpose()?;

    let tag_template = tag_template
        .map(TagTemplate::parse)
        .transpose()
        .map_err(ConfigError::Tag)?;

    let previous_tag_templates = previous_tag_templates
        .unwrap_or_default()
        .iter()
        .map(|template| TagTemplate::parse(template))
        .collect::<Result<Vec<_>, _>>()
        .map_err(ConfigError::Tag)?;

    let changelog = changelog
        .map(|s| {
            callisto_model::workspace_relative(s).map_err(|_err| ConfigError::InvalidChangelogPath {
                pattern: pattern_display.to_string(),
                value: s.to_string(),
            })
        })
        .transpose()?;

    let pre_major_inference = pre_major_inference.map(parse_pre_major_policy).transpose()?;

    let publish_to = publish_to
        .map(|targets| {
            targets
                .iter()
                .map(|value| {
                    parse_publish_target(value, registries).ok_or_else(|| ConfigError::InvalidPublishTarget {
                        path: callisto_toml.to_path_buf(),
                        location: format!("{error_prefix} publish-to"),
                        value: value.clone(),
                    })
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .transpose()?;

    Ok(PackageConfig {
        release_trigger,
        publish_to,
        tag_template,
        previous_tag_templates,
        changelog,
        pre_major_inference,
    })
}

/// The workspace config file at the workspace root.
pub const CONFIG_FILE: &str = "callisto.toml";

/// Reads and parses `root/callisto.toml` (absent means empty), then [`resolve`]s it.
pub fn load(root: &Path) -> Result<ResolvedConfig, ConfigError> {
    let callisto_toml = root.join(CONFIG_FILE);
    let content = callisto_model::strict_fs::read_optional(&callisto_toml).map_err(|e| ConfigError::Read {
        path: callisto_toml.clone(),
        message: e.to_string(),
    })?;
    load_text(root, content.as_deref())
}

/// [`load`] for `callisto.toml` text read elsewhere, such as from a commit; `None` means the file is absent.
pub(crate) fn load_text(root: &Path, content: Option<&str>) -> Result<ResolvedConfig, ConfigError> {
    let raw = match content {
        Some(content) => parse_raw(&root.join(CONFIG_FILE), content)?,
        None => RawConfig::default(),
    };
    resolve(root, raw)
}

/// Parses `callisto.toml` text, telling a syntax error from an unknown key and from a misfit value.
pub fn parse_raw(path: &Path, text: &str) -> Result<RawConfig, ConfigError> {
    let text = callisto_model::strict_fs::strip_bom(text);
    let error = match toml::from_str::<RawConfig>(text) {
        Ok(raw) => return Ok(raw),
        Err(error) => error,
    };
    let (path, message) = (path.to_path_buf(), error.to_string());
    Err(if toml::from_str::<toml::Table>(text).is_err() {
        ConfigError::ParseToml { path, message }
    } else if error.message().starts_with("unknown field") {
        ConfigError::UnknownField { path, message }
    } else {
        ConfigError::InvalidValue { path, message }
    })
}

/// Validates and defaults an already-parsed config for the workspace at `root`.
pub fn resolve(root: &Path, raw: RawConfig) -> Result<ResolvedConfig, ConfigError> {
    let callisto_toml = root.join(CONFIG_FILE);
    let mut provenance = BTreeMap::new();
    let product_release = raw.release.map(resolve_product_release).transpose()?;

    let changesets_dir_str = raw
        .changesets
        .as_ref()
        .and_then(|c| c.dir.as_deref())
        .unwrap_or(".changeset");

    // Reject an absolute or `..` changesets.dir; check components because the directory may not exist yet.
    let changesets_dir =
        callisto_model::workspace_relative(changesets_dir_str).map_err(|_err| ConfigError::InvalidChangesetsDir {
            dir: changesets_dir_str.to_string(),
        })?;

    let cascade_raw = raw.cascade.unwrap_or_default();
    if cascade_raw.mode.is_some() {
        provenance.insert(ConfigKey::CASCADE_MODE, ConfigProvenance::Explicit);
    }
    let mode = match cascade_raw.mode.as_deref() {
        Some("always") => CascadeMode::Always,
        Some("out-of-range") | None => CascadeMode::OutOfRange,
        Some(other) => {
            return Err(ConfigError::InvalidCascadeMode {
                path: callisto_toml,
                found: other.to_string(),
            })
        }
    };

    if cascade_raw.bump_severity.is_some() {
        provenance.insert(ConfigKey::CASCADE_BUMP_SEVERITY, ConfigProvenance::Explicit);
    }
    let bump_severity = match cascade_raw.bump_severity.as_deref() {
        Some("minor") => CascadeBumpSeverity::Minor,
        Some("patch") | None => CascadeBumpSeverity::Patch,
        Some(other) => {
            return Err(ConfigError::InvalidBumpSeverity {
                found: other.to_string(),
            })
        }
    };

    let peer_escalation = cascade_raw.peer_escalation.unwrap_or(false);
    if cascade_raw.peer_escalation.is_some() {
        provenance.insert(ConfigKey::CASCADE_PEER_ESCALATION, ConfigProvenance::Explicit);
    }

    let preserve_npm_ranges = cascade_raw.preserve_npm_ranges.unwrap_or(true);
    if cascade_raw.preserve_npm_ranges.is_some() {
        provenance.insert(ConfigKey::CASCADE_PRESERVE_NPM_RANGES, ConfigProvenance::Explicit);
    }

    let validation_raw = raw.validation.unwrap_or_default();
    let allow_empty_changesets = validation_raw.allow_empty_changesets.unwrap_or(false);
    if validation_raw.allow_empty_changesets.is_some() {
        provenance.insert(ConfigKey::VALIDATION_ALLOW_EMPTY_CHANGESETS, ConfigProvenance::Explicit);
    }

    let changelog_raw = raw.changelog.unwrap_or_default();
    let changelog_repository = changelog_raw
        .repository
        .map(|value| {
            GitHubRepository::parse(&value).map_err(|error| ConfigError::InvalidValue {
                path: callisto_toml.clone(),
                message: format!("`changelog.repository` is `{value}`, which is not `owner/repo`: {error}"),
            })
        })
        .transpose()?;
    let changelog_layout = match changelog_raw.layout.as_deref() {
        Some("grouped") | None => ChangelogLayout::Grouped,
        Some("flat") => ChangelogLayout::Flat,
        Some(other) => {
            return Err(ConfigError::InvalidChangelogLayout {
                path: callisto_toml,
                found: other.to_string(),
            })
        }
    };

    let mut registries: BTreeMap<RegistryKey, RegistryConfig> = PREDECLARED_REGISTRIES
        .into_iter()
        .map(|(name, kind)| {
            let registry = RegistryConfig {
                kind,
                url: None,
                publish_url: None,
                confirm_timeout: None,
                publish_timeout: None,
            };
            (RegistryKey(name.to_owned()), registry)
        })
        .collect();

    if let Some(raw_regs) = raw.registries {
        for (k_str, reg) in raw_regs {
            let key = configured_registry_key(&callisto_toml, k_str)?;
            let predeclared_kind = PREDECLARED_REGISTRIES
                .into_iter()
                .find_map(|(name, kind)| (name == key.as_str()).then_some(kind));
            let kind = match reg.kind.as_deref() {
                Some("cargo") => Ecosystem::Cargo,
                Some("npm") => Ecosystem::Npm,
                Some("pypi") => Ecosystem::Pypi,
                None => predeclared_kind.ok_or_else(|| ConfigError::RegistryKindMissing {
                    registry: key.as_str().to_owned(),
                })?,
                Some(other) => {
                    return Err(ConfigError::InvalidRegistryKind {
                        path: callisto_toml.clone(),
                        registry: key.as_str().to_owned(),
                        found: other.to_owned(),
                        expected: "`cargo`, `npm` or `pypi`".to_owned(),
                    })
                }
            };
            if let Some(predeclared) = predeclared_kind
                && predeclared != kind
            {
                return Err(ConfigError::InvalidRegistryKind {
                    path: callisto_toml.clone(),
                    registry: key.as_str().to_owned(),
                    found: kind.prefix().to_owned(),
                    expected: format!("`{}`", predeclared.prefix()),
                });
            }
            if reg.publish_url.is_some() && kind != Ecosystem::Pypi {
                return Err(ConfigError::RegistryPublishUrlNotPypi {
                    path: callisto_toml.clone(),
                    registry: key.as_str().to_owned(),
                    kind: kind.prefix().to_owned(),
                });
            }
            if reg.url.is_some() && kind == Ecosystem::Cargo {
                return Err(ConfigError::CargoRegistryUrl {
                    path: callisto_toml.clone(),
                    registry: key.as_str().to_owned(),
                });
            }
            let registry_duration =
                |field: &str, value: Option<&str>| match value {
                    None => Ok(None),
                    Some(text) => super::duration::parse_duration(text).map(Some).ok_or_else(|| {
                        ConfigError::InvalidRegistryTimeout {
                            path: callisto_toml.clone(),
                            registry: key.as_str().to_owned(),
                            field: field.to_owned(),
                            value: text.to_owned(),
                        }
                    }),
                };
            let confirm_timeout = registry_duration("confirm-timeout", reg.confirm_timeout.as_deref())?;
            let publish_timeout = registry_duration("publish-timeout", reg.publish_timeout.as_deref())?;
            registries.insert(
                key,
                RegistryConfig {
                    kind,
                    url: reg.url,
                    publish_url: reg.publish_url,
                    confirm_timeout,
                    publish_timeout,
                },
            );
        }
    }

    let raw_groups = RawGroupTable {
        fixed: raw.fixed_group.unwrap_or_default(),
        linked: raw.linked_group.unwrap_or_default(),
    };
    GroupTable::validate_syntactic(&raw_groups)?;

    if !raw_groups.fixed.is_empty() {
        provenance.insert(ConfigKey::FIXED_GROUP, ConfigProvenance::Explicit);
    }
    if !raw_groups.linked.is_empty() {
        provenance.insert(ConfigKey::LINKED_GROUP, ConfigProvenance::Explicit);
    }

    // Resolve [[package]] blocks into per-package override rules, keeping declaration order.
    let mut packages: Vec<(PackageMatch, PackageConfig)> = Vec::new();
    for raw_pkg in raw.package.unwrap_or_default() {
        ConfigError::require_qualified(&raw_pkg.pattern, "[[package]] match")?;
        let invalid_match = |reason: String| ConfigError::InvalidPackageMatch {
            path: callisto_toml.clone(),
            location: "[[package]] match".to_owned(),
            pattern: raw_pkg.pattern.clone(),
            reason,
        };
        let rule = PackageMatch::parse(&raw_pkg.pattern).map_err(invalid_match)?;
        if matches!(rule, PackageMatch::Glob(_)) && raw_pkg.previous_tag_templates.is_some() {
            return Err(invalid_match(
                "the glob also sets previous-tag-templates, which names one package's old tags; give it an exact match or drop the key"
                    .to_owned(),
            ));
        }

        if raw_pkg.release_trigger.is_some() {
            provenance.insert(ConfigKey::RELEASE_TRIGGER, ConfigProvenance::Explicit);
        }
        if raw_pkg.tag_template.is_some() {
            provenance.insert(ConfigKey::TAG_TEMPLATE, ConfigProvenance::Explicit);
        }
        if raw_pkg.pre_major_inference.is_some() {
            provenance.insert(ConfigKey::PRE_MAJOR_INFERENCE, ConfigProvenance::Explicit);
        }

        let cfg = parse_package_config_fields(
            &callisto_toml,
            "[[package]]",
            &raw_pkg.pattern,
            raw_pkg.release_trigger.as_deref(),
            raw_pkg.tag_template.as_deref(),
            raw_pkg.previous_tag_templates.as_deref(),
            raw_pkg.changelog.as_deref(),
            raw_pkg.pre_major_inference.as_deref(),
            raw_pkg.publish_to.as_deref(),
            &registries,
        )?;

        packages.push((rule, cfg));
    }

    Ok(ResolvedConfig {
        root: root.to_path_buf(),
        changesets_dir,
        cascade: CascadeConfig {
            mode,
            bump_severity,
            peer_escalation,
            preserve_npm_ranges,
        },
        validation: ValidationConfig { allow_empty_changesets },
        changelog_layout,
        changelog_repository,
        product_release,
        registries,
        packages,
        groups: GroupTable::default(),
        raw_groups,
        provenance,
    })
}

#[cfg(test)]
mod tests;
