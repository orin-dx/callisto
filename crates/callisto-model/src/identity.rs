use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};

use crate::{Ecosystem, ModelError};

// String wire leaves retain their domain names when used as schema definitions.
macro_rules! string_json_schema {
    ($name:ident) => {
        impl ::schemars::JsonSchema for $name {
            fn schema_name() -> ::std::borrow::Cow<'static, str> {
                ::std::borrow::Cow::Borrowed(stringify!($name))
            }

            fn schema_id() -> ::std::borrow::Cow<'static, str> {
                ::std::borrow::Cow::Borrowed(concat!(module_path!(), "::", stringify!($name)))
            }

            fn json_schema(generator: &mut ::schemars::SchemaGenerator) -> ::schemars::Schema {
                <String as ::schemars::JsonSchema>::json_schema(generator)
            }
        }
    };
}

pub(crate) use string_json_schema;

/// A package's stable internal key: its workspace-relative directory. Promotion to `eco/name` never changes it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackageKey(PathBuf);

impl PackageKey {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        PackageKey(dir.into())
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl fmt::Display for PackageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.display())
    }
}

/// Validated package identity across ecosystems (`name` or `ecosystem/name`).
///
/// Fields are private so an invalid identity (empty, leading `/`, leading `-`, or `..`) cannot be constructed.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct PackageId {
    ecosystem: Option<Ecosystem>,
    name: String,
}

string_json_schema!(PackageId);

impl PackageId {
    /// Parses package identity string.
    ///
    /// # Errors
    ///
    /// Returns `Err` if `s` is empty, starts with `/`, starts with `-`, contains `..`, or has a known ecosystem prefix
    /// followed by an invalid name.
    pub fn parse(s: &str) -> Result<Self, PackageIdParseError> {
        if s.is_empty() {
            return Err(PackageIdParseError::Empty);
        }
        if s.starts_with('/') {
            return Err(PackageIdParseError::LeadingSlash { raw: s.to_string() });
        }
        if s.starts_with('-') {
            return Err(PackageIdParseError::LeadingHyphen { raw: s.to_string() });
        }
        if has_parent_dir_segment(s) {
            return Err(PackageIdParseError::PathTraversal { raw: s.to_string() });
        }

        if let Some((prefix, remainder)) = s.split_once(':')
            && let Some(ecosystem) = Ecosystem::from_prefix(prefix)
        {
            Self::validate_prefixed_remainder(s, ecosystem, prefix, remainder)?;
            return Ok(Self {
                ecosystem: Some(ecosystem),
                name: remainder.to_string(),
            });
        }

        if let Some((prefix, remainder)) = s.split_once('/')
            && let Some(ecosystem) = Ecosystem::from_prefix(prefix)
        {
            Self::validate_prefixed_remainder(s, ecosystem, prefix, remainder)?;
            return Ok(Self {
                ecosystem: Some(ecosystem),
                name: remainder.to_string(),
            });
        }

        Ok(Self {
            ecosystem: None,
            name: s.to_string(),
        })
    }

    /// Constructs a validated bare (unqualified) package identity.
    pub fn bare(name: impl AsRef<str>) -> Result<Self, PackageIdParseError> {
        let name = name.as_ref();
        if name.is_empty() {
            return Err(PackageIdParseError::Empty);
        }
        if name.starts_with('/') {
            return Err(PackageIdParseError::LeadingSlash { raw: name.to_string() });
        }
        if name.starts_with('-') {
            return Err(PackageIdParseError::LeadingHyphen { raw: name.to_string() });
        }
        if has_parent_dir_segment(name) {
            return Err(PackageIdParseError::PathTraversal { raw: name.to_string() });
        }
        if let Some(prefix) = Self::known_ecosystem_prefix(name) {
            return Err(PackageIdParseError::UnexpectedEcosystemPrefix {
                raw: name.to_string(),
                prefix: prefix.to_string(),
            });
        }
        Ok(Self {
            ecosystem: None,
            name: name.to_string(),
        })
    }

    /// Constructs a validated ecosystem-qualified package identity.
    pub fn prefixed(ecosystem: Ecosystem, name: impl AsRef<str>) -> Result<Self, PackageIdParseError> {
        let name = name.as_ref();
        let prefix = ecosystem.prefix();
        let raw = format!("{prefix}/{name}");
        Self::validate_prefixed_remainder(&raw, ecosystem, prefix, name)?;
        Ok(Self {
            ecosystem: Some(ecosystem),
            name: name.to_string(),
        })
    }

    /// Promotes this identity to `ecosystem`, enforcing `ecosystem`'s name rules.
    pub fn with_ecosystem(&self, ecosystem: Ecosystem) -> Result<Self, PackageIdParseError> {
        Self::prefixed(ecosystem, &self.name)
    }

    /// Strips any ecosystem qualifier from this identity, enforcing bare-identity rules.
    pub fn as_bare(&self) -> Result<Self, PackageIdParseError> {
        Self::bare(&self.name)
    }

    fn known_ecosystem_prefix(s: &str) -> Option<&str> {
        for sep in [':', '/'] {
            if let Some((prefix, _)) = s.split_once(sep)
                && Ecosystem::from_prefix(prefix).is_some()
            {
                return Some(prefix);
            }
        }
        None
    }

    /// Shared validation for the remainder of an ecosystem-prefixed id (the part
    /// after the `:` or `/` separator), used by both prefixed forms in [`Self::parse`].
    fn validate_prefixed_remainder(
        raw: &str,
        ecosystem: Ecosystem,
        prefix: &str,
        remainder: &str,
    ) -> Result<(), PackageIdParseError> {
        if remainder.is_empty() {
            return Err(PackageIdParseError::EmptyNameAfterPrefix {
                raw: raw.to_string(),
                prefix: prefix.to_string(),
            });
        }
        if remainder.starts_with('/') {
            return Err(PackageIdParseError::LeadingSlash { raw: raw.to_string() });
        }
        if remainder.starts_with('-') {
            return Err(PackageIdParseError::LeadingHyphen { raw: raw.to_string() });
        }
        // PyPI (PEP 503) allows consecutive dots inside names like `My..Lib`; only `..` path segments are traversal
        // there, whereas Cargo and npm forbid `..` anywhere.
        let invalid_dots = match ecosystem {
            Ecosystem::Pypi => has_parent_dir_segment(remainder),
            Ecosystem::Cargo | Ecosystem::Npm => remainder.contains(".."),
        };
        if invalid_dots {
            return Err(PackageIdParseError::PathTraversal { raw: raw.to_string() });
        }
        Ok(())
    }

    /// The slash form of a colon-qualified reference (`cargo:foo` becomes `cargo/foo`), or `None` when `s` is not one.
    pub fn colon_form_canonical(s: &str) -> Option<String> {
        let (prefix, remainder) = s.split_once(':')?;
        (Ecosystem::from_prefix(prefix).is_some() && !remainder.is_empty()).then(|| format!("{prefix}/{remainder}"))
    }

    /// Returns the canonical display form: bare names as-is, prefixed ids as `ecosystem/name`.
    pub fn display_name(&self) -> String {
        match self.ecosystem {
            None => self.name.clone(),
            Some(ecosystem) => format!("{}/{}", ecosystem.prefix(), self.name),
        }
    }

    /// Returns the ecosystem this id is scoped to, or `None` for a bare id.
    pub fn ecosystem(&self) -> Option<Ecosystem> {
        self.ecosystem
    }

    /// Returns the package name without any ecosystem prefix.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// True when `s` contains a `..` path-traversal segment (`..`, `../x`, `x/..`, or `a\..\b`).
fn has_parent_dir_segment(s: &str) -> bool {
    s.split(['/', '\\']).any(|segment| segment == "..")
}

impl fmt::Display for PackageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_name())
    }
}

impl FromStr for PackageId {
    type Err = PackageIdParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        PackageId::parse(s)
    }
}

impl PartialOrd for PackageId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PackageId {
    fn cmp(&self, other: &Self) -> Ordering {
        let key_self = (self.ecosystem(), self.name());
        let key_other = (other.ecosystem(), other.name());
        key_self.cmp(&key_other)
    }
}

impl Serialize for PackageId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.display_name())
    }
}

impl TryFrom<String> for PackageId {
    type Error = PackageIdParseError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

/// A manifest-declared package name. Names a registry treats as one project are equal: PyPI per PEP 503, Cargo
/// ignoring case and `-`/`_`, every other ecosystem exact. Keeps the spelling the manifest used.
#[derive(Clone, Debug)]
pub struct NativeName {
    ecosystem: Ecosystem,
    spelling: String,
    key: String,
}

impl NativeName {
    pub fn new(ecosystem: Ecosystem, name: &str) -> Self {
        let key = match ecosystem {
            Ecosystem::Pypi => crate::normalize_pypi_project_name(name),
            Ecosystem::Cargo => name.to_lowercase().replace('_', "-"),
            Ecosystem::Npm => name.to_owned(),
        };
        NativeName {
            ecosystem,
            spelling: name.to_owned(),
            key,
        }
    }

    pub fn ecosystem(&self) -> Ecosystem {
        self.ecosystem
    }

    /// The spelling the manifest declared.
    pub fn as_str(&self) -> &str {
        &self.spelling
    }
}

impl PartialEq for NativeName {
    fn eq(&self, other: &Self) -> bool {
        self.ecosystem == other.ecosystem && self.key == other.key
    }
}

impl Eq for NativeName {}

impl std::hash::Hash for NativeName {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.ecosystem.hash(state);
        self.key.hash(state);
    }
}

impl PartialOrd for NativeName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for NativeName {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.ecosystem, &self.key).cmp(&(other.ecosystem, &other.key))
    }
}

/// Errors produced by [`PackageId::parse`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PackageIdParseError {
    #[error("package identity is empty")]
    Empty,
    #[error("package identity `{raw}` has ecosystem prefix `{prefix}` but no name after it")]
    EmptyNameAfterPrefix { raw: String, prefix: String },
    #[error("`{raw}` starts with `/`")]
    LeadingSlash { raw: String },
    #[error("package identity `{raw}` contains path traversal `..`")]
    PathTraversal { raw: String },
    #[error("package identity `{raw}` starts with `-`, which could be misread as a command-line flag")]
    LeadingHyphen { raw: String },
    #[error("bare package identity `{raw}` starts with ecosystem prefix `{prefix}`")]
    UnexpectedEcosystemPrefix { raw: String, prefix: String },
}

/// Defines the `as_str`/`Display` pair shared by every single-field `String`
/// newtype in this crate, regardless of how the rest of the type (fields,
/// derives, serde impls) is shaped.
macro_rules! string_newtype_display {
    ($name:ident) => {
        impl $name {
            #[doc = concat!("Returns the ", stringify!($name), " as a string slice.")]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

pub(crate) use string_newtype_display;

/// Defines a plain single-field `String` newtype: the common derive list,
/// `#[schemars(with = "String")]`, transparent (unvalidated) serde, `as_str`,
/// and `Display`. For newtypes that validate on construction/deserialize
/// (e.g. [`TagName`](crate::tag::TagName), [`CommitSha`]), use
/// [`string_newtype_display!`] instead and hand-write the rest.
macro_rules! string_newtype {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
        #[schemars(with = "String")]
        #[serde(transparent)]
        pub struct $name(pub String);

        string_newtype_display!($name);
    };
}

string_newtype! {
    /// A group name for fixed or linked package groups.
    GroupName
}

/// Group kind: Fixed vs Linked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    Fixed,
    Linked,
}

string_newtype! {
    /// Registry key string e.g. "crates-io", "npm".
    RegistryKey
}

impl RegistryKey {
    /// Well-known registry key for crates.io.
    pub const CRATES_IO: &'static str = "crates-io";
    /// Well-known registry key for the npm registry.
    pub const NPM: &'static str = "npm";
    /// Well-known registry key for PyPI.
    pub const PYPI: &'static str = "pypi";

    /// User-facing registry name for help text and rendered output, e.g. `crates.io` for `crates-io`.
    pub fn display_name(&self) -> &str {
        match self.as_str() {
            Self::CRATES_IO => "crates.io",
            Self::NPM => "npm",
            Self::PYPI => "PyPI",
            other => other,
        }
    }
}

/// A 40-character hex Git commit SHA.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct CommitSha(String);

string_json_schema!(CommitSha);

impl AsRef<str> for CommitSha {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl CommitSha {
    /// Parses a 40-character hexadecimal Git commit SHA, trimming surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns `Err(ModelError::InvalidCommitSha)` if the trimmed input is not exactly 40 ASCII hex digits.
    pub fn parse(s: &str) -> Result<Self, ModelError> {
        let trimmed = s.trim();
        if trimmed.len() != 40 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ModelError::InvalidCommitSha {
                raw: s.to_string(),
                reason: "must be exactly 40 hexadecimal characters".to_string(),
            });
        }
        Ok(CommitSha(trimmed.to_lowercase()))
    }

    /// Returns the full 40-character lowercase hex SHA.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the first 7 characters of the SHA, matching git's short-ref convention.
    pub fn short(&self) -> &str {
        &self.0[..7]
    }
}

impl Serialize for CommitSha {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl TryFrom<String> for CommitSha {
    type Error = ModelError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

/// A Git branch name, taken whole from a full ref so a slash inside it is never mistaken for a ref separator.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BranchName(String);

impl BranchName {
    /// `refs/heads/release/next` -> `release/next`; `None` for any other ref.
    pub fn from_full_ref(reference: &str) -> Option<Self> {
        Self::strip(reference, "refs/heads/")
    }

    /// `refs/remotes/origin/release/next` -> `release/next` for `remote` `origin`; `None` for any other ref.
    pub fn from_remote_ref(reference: &str, remote: &str) -> Option<Self> {
        Self::strip(reference, &format!("refs/remotes/{remote}/"))
    }

    /// The branch a repository with no other signal defaults to.
    pub fn fallback() -> Self {
        Self("main".to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn strip(reference: &str, prefix: &str) -> Option<Self> {
        let branch = reference.trim().strip_prefix(prefix)?;
        (!branch.is_empty()).then(|| Self(branch.to_owned()))
    }
}

impl std::fmt::Display for BranchName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
pub(crate) fn assert_string_wire_schema<T>(value: &T, name: &str, wire: &str)
where
    T: JsonSchema + Serialize + serde::de::DeserializeOwned,
{
    assert_string_wire_encoding(value, name, wire);
    for invalid in [
        serde_json::json!({ "raw": wire }),
        serde_json::json!([wire]),
        serde_json::json!(1),
        serde_json::json!(true),
        serde_json::Value::Null,
    ] {
        assert!(serde_json::from_value::<T>(invalid).is_err());
    }
}

/// For a type that is only ever written: its meaning depends on context the string does not carry.
#[cfg(test)]
pub(crate) fn assert_string_wire_encoding<T>(value: &T, name: &str, wire: &str)
where
    T: JsonSchema + Serialize,
{
    assert_eq!(
        serde_json::to_string(value).unwrap(),
        serde_json::to_string(wire).unwrap()
    );

    let root = serde_json::to_value(schemars::schema_for!(T)).unwrap();
    assert_eq!(root["title"], name);
    assert_eq!(root["type"], "string");
    assert_eq!(root["$schema"], "https://json-schema.org/draft/2020-12/schema");

    let mut generator = schemars::SchemaGenerator::default();
    let reference = serde_json::to_value(generator.subschema_for::<T>()).unwrap();
    assert_eq!(reference["$ref"], format!("#/$defs/{name}"));
    assert_eq!(
        generator.definitions()[name],
        <String as JsonSchema>::json_schema(&mut schemars::SchemaGenerator::default())
    );
}

#[cfg(test)]
#[allow(deprecated)]
mod tests;
