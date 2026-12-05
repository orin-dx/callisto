use serde::{Deserialize, Serialize, Serializer};

use crate::{Diagnostic, DiagnosticCode, DiagnosticSeverity, PackageId, Version, VersionGrammar, VersionParseError};

/// A validated tag template containing prefix, suffix, and exact `{version}` placement.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct TagTemplate {
    prefix: String,
    suffix: String,
}

impl TagTemplate {
    pub fn parse(raw: &str) -> Result<Self, TagTemplateError> {
        let version_marker = "{version}";
        let count = raw.matches(version_marker).count();
        if count == 0 {
            if let Some(start) = raw.find('{')
                && let Some(end) = raw[start..].find('}')
            {
                let placeholder = &raw[start + 1..start + end];
                return Err(TagTemplateError::UnknownPlaceholder {
                    template: raw.to_string(),
                    placeholder: placeholder.to_string(),
                });
            }
            return Err(TagTemplateError::MissingVersionPlaceholder {
                template: raw.to_string(),
            });
        }
        if count > 1 {
            return Err(TagTemplateError::MultipleVersionPlaceholders {
                template: raw.to_string(),
                count,
            });
        }

        let (prefix, suffix) = raw
            .split_once(version_marker)
            .expect("the template was checked to contain the version marker");

        if prefix.is_empty() && suffix.is_empty() {
            return Err(TagTemplateError::NoLiteralAnchor {
                template: raw.to_string(),
            });
        }

        for (part, _name) in [(prefix, "prefix"), (suffix, "suffix")] {
            for ch in part.chars() {
                if matches!(ch, '*' | '?' | '[' | ']') {
                    return Err(TagTemplateError::GlobMetacharacterInLiteral {
                        template: raw.to_string(),
                        ch,
                    });
                }
            }
        }

        let test_render = format!("{prefix}1.0.0{suffix}");
        if !is_valid_git_ref_name(&test_render) {
            return Err(TagTemplateError::InvalidGitRefName {
                template: raw.to_string(),
                rendered: test_render,
            });
        }

        Ok(TagTemplate {
            prefix: prefix.to_string(),
            suffix: suffix.to_string(),
        })
    }

    /// `{display id}@{version}`: the bare name while it is unique, and `eco/name` once a same-named package exists.
    pub fn default_for(id: &PackageId) -> Self {
        TagTemplate {
            prefix: format!("{}@", id.display_name()),
            suffix: String::new(),
        }
    }

    pub fn render(&self, version: &Version) -> TagName {
        // Unchecked: `prefix`/`suffix` passed `is_valid_git_ref_name` at `TagTemplate::parse`, and
        // `version.render()` is trusted output that starts with a digit, so no leading `-` or control
        // character can reach `git`.
        TagName::new_unchecked(format!("{}{}{}", self.prefix, version.render(), self.suffix))
    }

    /// The literal text before `{version}`, which every tag the template renders begins with.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn extract_version_str<'a>(&self, tag: &'a str) -> Option<&'a str> {
        if !tag.starts_with(&self.prefix) || !tag.ends_with(&self.suffix) {
            return None;
        }
        let end_idx = tag.len() - self.suffix.len();
        if end_idx < self.prefix.len() {
            return None;
        }
        Some(&tag[self.prefix.len()..end_idx])
    }

    pub fn as_str(&self) -> String {
        format!("{}{{version}}{}", self.prefix, self.suffix)
    }
}

impl Serialize for TagTemplate {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.as_str())
    }
}

impl TryFrom<String> for TagTemplate {
    type Error = TagTemplateError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

fn is_valid_git_ref_name(s: &str) -> bool {
    if s.is_empty() || s.starts_with('/') || s.ends_with('/') || s.contains("//") || s == "@" {
        return false;
    }
    // A leading `-` is a legal ref name, but callers pass it as a bare positional to `git tag`,
    // which reads it as an option; reject it so a `tag-template` can never produce one.
    if s.starts_with('-') {
        return false;
    }
    if s.contains("..") || s.contains("@{") {
        return false;
    }
    for component in s.split('/') {
        if component.starts_with('.') || component.ends_with(".lock") {
            return false;
        }
    }
    for ch in s.chars() {
        if ch.is_ascii_control() || ch == ' ' || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\') {
            return false;
        }
    }
    true
}

use schemars::JsonSchema;

/// Rendered Git tag name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, JsonSchema, Deserialize)]
#[schemars(with = "String")]
#[serde(try_from = "String")]
pub struct TagName(String);

impl TagName {
    /// Parses a Git tag name, rejecting anything `git check-ref-format`
    /// would reject (control characters, `..`, `@{`, a `.lock`-suffixed or
    /// leading-`.` component, reserved characters, and the rest of
    /// the remaining Git ref-name rules) plus a leading `-`, which is a legal Git
    /// ref character but would be read as a flag by any CLI argument
    /// parser (`git`, `gh`, ...) a tag name is later passed to bare.
    pub fn parse(s: &str) -> Result<Self, TagNameError> {
        if is_valid_git_ref_name(s) {
            Ok(Self(s.to_string()))
        } else {
            Err(TagNameError::InvalidGitRefName { name: s.to_string() })
        }
    }

    /// Constructs a tag name without validating it against
    /// Git ref-name rules. Restricted to call sites that can prove
    /// their input is already safe -- see the call site's own comment for
    /// its specific justification. Prefer [`TagName::parse`] everywhere else.
    pub fn new_unchecked(name: String) -> Self {
        Self(name)
    }
}

crate::identity::string_newtype_display!(TagName);

impl Serialize for TagName {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl TryFrom<String> for TagName {
    type Error = TagNameError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

/// Errors produced while parsing a [`TagName`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TagNameError {
    #[error("`{name}` is not a valid Git tag name")]
    InvalidGitRefName { name: String },
}

/// Resolved most recent release tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastTag {
    pub name: TagName,
    pub version: Version,
}

/// Output of last_tag_for pure selection algorithm.
#[derive(Clone, Debug, Default)]
pub struct LastTagSelection {
    pub chosen: Option<LastTag>,
    pub skipped: Vec<Diagnostic>,
}

/// Every candidate that parses, newest first, with a warning for each that does not.
#[derive(Clone, Debug, Default)]
pub struct RankedTags {
    pub ordered: Vec<LastTag>,
    pub skipped: Vec<Diagnostic>,
}

/// Parses each candidate once and orders the versions newest first; equal versions put the greater tag name first.
pub fn rank_tags<'a>(
    template: &TagTemplate,
    grammar: VersionGrammar,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Result<RankedTags, VersionParseError> {
    let mut ordered = Vec::new();
    let mut skipped = Vec::new();

    for candidate in candidates {
        let Some(extracted) = template.extract_version_str(candidate) else {
            continue;
        };

        match Version::parse(extracted, grammar) {
            // Unchecked: `candidate` matched the validated prefix/suffix around a parsed version (see
            // `TagTemplate::render`).
            Ok(version) => ordered.push(LastTag {
                name: TagName::new_unchecked(candidate.to_string()),
                version,
            }),
            Err(_) => {
                skipped.push(Diagnostic {
                    code: DiagnosticCode::TagGlobNonVersionMatch,
                    severity: DiagnosticSeverity::Warning,
                    message: format!(
                        "tag candidate `{candidate}` matched glob but placeholder `{extracted}` is not a valid {grammar:?} version"
                    ),
                    package: None,
                    path: None,
                    escalated_by: None,
                    governed_by: None,
                });
            }
        }
    }

    let mut mismatch = None;
    ordered.sort_by(|left, right| match right.version.compare(&left.version) {
        Ok(order) => order.then_with(|| right.name.as_str().cmp(left.name.as_str())),
        Err(_) => {
            mismatch.get_or_insert_with(|| VersionParseError {
                raw: right.version.render().to_string(),
                grammar,
                message: "grammar mismatch during candidate selection".to_string(),
            });
            std::cmp::Ordering::Equal
        }
    });
    match mismatch {
        Some(error) => Err(error),
        None => Ok(RankedTags { ordered, skipped }),
    }
}

/// Pure tag selection algorithm: the newest of [`rank_tags`].
pub fn select_last_tag<'a>(
    template: &TagTemplate,
    grammar: VersionGrammar,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Result<LastTagSelection, VersionParseError> {
    let ranked = rank_tags(template, grammar, candidates)?;
    Ok(LastTagSelection {
        chosen: ranked.ordered.into_iter().next(),
        skipped: ranked.skipped,
    })
}

#[derive(Clone, Debug, thiserror::Error, miette::Diagnostic, PartialEq, Eq)]
#[non_exhaustive]
pub enum TagTemplateError {
    #[error("tag template `{template}` contains no `{{version}}` placeholder")]
    #[diagnostic(code(E259), help("Add a `{{version}}` placeholder to the tag template."))]
    MissingVersionPlaceholder { template: String },

    #[error("tag template `{template}` contains `{{version}}` {count} times; exactly one is required")]
    #[diagnostic(code(E260), help("Use exactly one `{{version}}` placeholder in the tag template."))]
    MultipleVersionPlaceholders { template: String, count: usize },

    #[error("tag template `{template}` contains unknown placeholder `{{{placeholder}}}`; the only placeholder is `{{version}}`")]
    #[diagnostic(
        code(E261),
        help("Remove the unknown placeholder; `{{version}}` is the only placeholder supported.")
    )]
    UnknownPlaceholder { template: String, placeholder: String },

    #[error("tag template `{template}` contains glob metacharacter `{ch}` outside the `{{version}}` placeholder")]
    #[diagnostic(code(E262), help("Remove the glob metacharacter from the template's literal text."))]
    GlobMetacharacterInLiteral { template: String, ch: char },

    #[error("tag template `{template}` has no literal text around `{{version}}`; its tag glob would be `*`")]
    #[diagnostic(
        code(E263),
        help("Add literal text before or after `{{version}}` so the tag glob is not `*`.")
    )]
    NoLiteralAnchor { template: String },

    #[error("tag template `{template}` renders `{rendered}`, which is not a legal git ref name")]
    #[diagnostic(
        code(E264),
        help("Change the tag template so its rendered form is a legal Git ref name.")
    )]
    InvalidGitRefName { template: String, rendered: String },
}

#[cfg(test)]
mod tests;
