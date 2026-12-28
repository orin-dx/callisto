use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawConfig {
    pub changesets: Option<RawChangesetsConfig>,
    pub cascade: Option<RawCascadeConfig>,
    pub validation: Option<RawValidationConfig>,
    pub changelog: Option<RawChangelogConfig>,
    pub release: Option<RawProductReleaseConfig>,
    pub registries: Option<BTreeMap<String, RawRegistryConfig>>,
    pub package: Option<Vec<RawPackageConfig>>,
    #[serde(rename = "package-set")]
    pub package_set: Option<Retired<PackageSetMoved>>,
    #[serde(rename = "fixed-group")]
    pub fixed_group: Option<Vec<crate::config::groups::RawGroup>>,
    #[serde(rename = "linked-group")]
    pub linked_group: Option<Vec<crate::config::groups::RawGroup>>,
}

/// Product binary release declaration. Credentials and provider endpoints are
/// intentionally excluded: this configuration only identifies immutable
/// intent slots; execution receives credentials from its caller.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawProductReleaseConfig {
    #[serde(rename = "product-package")]
    pub product_package: String,
    /// Binary artifacts attached to the product's forge release. Each names the
    /// package that builds it, so an artifact need not come from the product.
    #[serde(default)]
    pub artifact: Vec<RawArtifactConfig>,
    /// Targets the product is built for; each becomes an artifact named by `asset-name`.
    #[serde(default)]
    pub targets: Vec<String>,
    /// Template naming each of `targets`; `{target}` is the only placeholder.
    #[serde(rename = "asset-name")]
    pub asset_name: Option<String>,
    #[serde(rename = "forge-repository")]
    pub forge_repository: Option<Retired<ForgeRepositoryMoved>>,
}

/// One declared release artifact. `target` is opaque to Callisto: it is passed
/// through to whatever builds the bytes, never parsed.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawArtifactConfig {
    pub package: String,
    pub target: String,
    #[serde(rename = "asset-name")]
    pub asset_name: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawChangesetsConfig {
    /// Workspace-root-relative. Always forward-slash-separated (`/`), never `\`, regardless
    /// of the OS this value was authored or is read on — `\` is a legal filename character
    /// on POSIX, not a separator, so a backslash-separated value would silently name a
    /// single oddly-named directory rather than a nested path the moment this file is read
    /// on a non-Windows host. Rejected if absolute or containing `..` components
    /// (`ConfigError::InvalidChangesetsDir`, E116).
    pub dir: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawCascadeConfig {
    pub mode: Option<String>,
    #[serde(rename = "bump-severity")]
    pub bump_severity: Option<String>,
    #[serde(rename = "peer-escalation")]
    pub peer_escalation: Option<bool>,
    #[serde(rename = "preserve-npm-ranges")]
    pub preserve_npm_ranges: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawChangelogConfig {
    pub layout: Option<String>,
    /// The GitHub repository (`owner/repo`) changelog compare and pull request links point at.
    pub repository: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawValidationConfig {
    #[serde(rename = "allow-empty-changesets")]
    pub allow_empty_changesets: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawRegistryConfig {
    pub kind: Option<String>,
    pub url: Option<String>,
    /// Where a `pypi` registry takes uploads when that differs from the index at `url`.
    #[serde(rename = "publish-url")]
    pub publish_url: Option<String>,
    /// How long a version this run published may take to appear on the registry (`90s`, `6m`, `1h`).
    #[serde(rename = "confirm-timeout")]
    pub confirm_timeout: Option<String>,
    /// The longest one publish command may run (`90s`, `15m`, `1h`).
    #[serde(rename = "publish-timeout")]
    pub publish_timeout: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawPackageConfig {
    #[serde(rename = "match")]
    pub pattern: String,
    #[serde(rename = "release-trigger")]
    pub release_trigger: Option<String>,
    #[serde(rename = "publish-to")]
    pub publish_to: Option<Vec<String>>,
    #[serde(rename = "tag-template")]
    pub tag_template: Option<String>,
    /// Earlier `tag-template`s whose tags stay discoverable as the last release.
    #[serde(rename = "previous-tag-templates")]
    pub previous_tag_templates: Option<Vec<String>>,
    /// Package-root-relative. Always forward-slash-separated (`/`), never `\` — same
    /// portability rule as `[changesets].dir` (see its doc comment): this value is parsed
    /// through `workspace_relative`, which only normalizes the *host* platform's native
    /// separator, so a `\`-separated value written on Windows is misread as one literal
    /// path component the moment the same config is read on a non-Windows host. Rejected
    /// if absolute or containing `..` components (`ConfigError::InvalidChangelogPath`, E113).
    pub changelog: Option<String>,
    #[serde(rename = "pre-major-inference")]
    pub pre_major_inference: Option<String>,
}

/// A key that moved: it is never `Some`, since deserializing it always fails with `K::MESSAGE`.
#[derive(Clone, Debug)]
pub struct Retired<K>(std::marker::PhantomData<K>);

pub trait RetiredKey {
    const MESSAGE: &'static str;
}

#[derive(Clone, Debug)]
pub struct PackageSetMoved;

impl RetiredKey for PackageSetMoved {
    const MESSAGE: &'static str = "unknown field `package-set`: rename it to `[[package]]`";
}

#[derive(Clone, Debug)]
pub struct ForgeRepositoryMoved;

impl RetiredKey for ForgeRepositoryMoved {
    const MESSAGE: &'static str = concat!(
        "unknown field `forge-repository`: move it to `[changelog] repository`, ",
        "which sets only changelog links; releases always go to `origin`'s GitHub repository"
    );
}

impl<'de, K: RetiredKey> Deserialize<'de> for Retired<K> {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(serde::de::Error::custom(K::MESSAGE))
    }
}
