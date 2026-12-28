#[cfg(test)]
mod tests;

use crate::Severity;
use yaml_rust2::{Yaml, YamlLoader};

/// The frontmatter key Changesets reserves for metadata; it names no package.
const METADATA_KEY: &str = "_";

use schemars::JsonSchema;

/// One parsed `.changeset/*.md` file: a frontmatter block of
/// `name: severity` entries, followed by a free-text summary.
///
/// Deliberately does not carry a filename or path — this crate is filesystem-free; a caller
/// that reads files off disk attaches the filename itself for sort ordering and error
/// context.
#[derive(Clone, Debug, PartialEq, Eq, JsonSchema)]
pub struct Changeset {
    pub entries: Vec<Entry>,
    pub summary: String,
}

/// One `"name": severity` frontmatter entry.
///
/// `name` is the raw string as written in the changeset — resolving it to a `PackageId`
/// (bare vs. `ecosystem/name`-prefixed) is a workspace-aware operation this crate cannot
/// perform and does not attempt.
#[derive(Clone, Debug, PartialEq, Eq, JsonSchema)]
pub struct Entry {
    pub name: String,
    pub severity: Severity,
}

#[derive(Debug, thiserror::Error, miette::Diagnostic, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The file holds no `---` delimiter at all.
    #[error("changeset has no `---` frontmatter delimiter")]
    #[diagnostic(code(E040), help("Start the changeset file with a `---` frontmatter delimiter."))]
    MissingFrontmatterStart,

    /// A `---` opened the frontmatter but no later line is `---`.
    #[error("frontmatter opened with `---` but was never closed with a `---` line")]
    #[diagnostic(code(E041), help("Ensure frontmatter block closes with `---`."))]
    UnclosedFrontmatter,

    /// The frontmatter is not YAML, or not a mapping.
    #[error("line {line}: frontmatter is not a YAML mapping of package names to change types: {reason}")]
    #[diagnostic(
        code(E044),
        help("Write each entry as `name: patch`, and quote a name that starts with `@`: `\"@scope/pkg\": minor`.")
    )]
    InvalidYaml { line: usize, reason: String },

    /// A key is not a non-empty YAML string.
    #[error("package name {found} is not a non-empty string")]
    #[diagnostic(
        code(E045),
        help("Use a non-empty package name in the changeset frontmatter, for example `\"my-pkg\": patch`.")
    )]
    InvalidName { found: String },

    /// The change type is not exactly one of `major | minor | patch | none`.
    #[error("invalid change type {found} for package {name:?}: expected one of major, minor, patch, none (lowercase)")]
    #[diagnostic(
        code(E046),
        help("Change the severity for `{name}` to `major`, `minor`, `patch`, or `none` (lowercase).")
    )]
    InvalidSeverity { name: String, found: String },

    /// The reserved `_` key holds something other than a YAML mapping or list.
    #[error("`_` is reserved for changeset metadata and must hold a YAML mapping or list")]
    #[diagnostic(
        code(E344),
        help("Write metadata as a valid YAML mapping or list under `_:`; no package can be named `_`.")
    )]
    InvalidMetadata,
}

#[derive(Debug, thiserror::Error, miette::Diagnostic, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// A changeset with one or more entries must have a non-empty summary.
    #[error("cannot write changeset: entries present but summary is empty or whitespace-only")]
    #[diagnostic(code(E056), help("Provide a non-empty summary describing the change."))]
    EmptySummary,

    /// `entries[index]`'s name is the empty string.
    #[error("entry {index} has an empty package name")]
    #[diagnostic(code(E057), help("Provide a non-empty package name for every changeset entry."))]
    EmptyName { index: usize },

    /// `entries[index]`'s name would not read back as itself: it holds a `"`, CR or LF (the grammar has no
    /// escaping and is line-based), is the reserved `_`, or repeats an earlier entry's name.
    #[error("entry {index} name {name:?} cannot be written so it reads back unchanged: a changeset name cannot contain `\"`, a carriage return or a line feed, be `_`, or repeat another entry")]
    #[diagnostic(
        code(E268),
        help("Rename the package so its name has no `\"`, carriage return or line feed and is not `_`, and name each package once.")
    )]
    NameNotRepresentable { index: usize, name: String },
}

/// Parses one `.changeset/*.md` file's contents as `@changesets/parse` does.
///
/// The frontmatter opens at the first `---` in the file and closes at the next line that is `---`; between them is a
/// YAML mapping of package name to change type, where the reserved `_` key holds metadata and names no package. The
/// rest of the file, trimmed, is the summary. CRLF and CR line endings read as LF.
pub fn parse_changeset(source: &str) -> Result<Changeset, ParseError> {
    let text = lf_line_ends(source);
    let open = text.find("---").ok_or(ParseError::MissingFrontmatterStart)?;
    let after_open = &text[open + 3..];
    let mut offset = 0;
    let mut close = None;
    for (index, line) in after_open.split('\n').enumerate() {
        if index > 0 && line.trim() == "---" {
            close = Some((offset, offset + line.len()));
            break;
        }
        offset += line.len() + 1;
    }
    let (yaml_end, summary_start) = close.ok_or(ParseError::UnclosedFrontmatter)?;
    let open_line = text[..open].matches('\n').count() + 1;
    Ok(Changeset {
        entries: entries(&after_open[..yaml_end], open_line)?,
        summary: after_open[summary_start..].trim().to_string(),
    })
}

/// CRLF and lone CR become LF, as the reader splits lines.
fn lf_line_ends(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The entries of a frontmatter `yaml` whose first line is line `first_line` of the file.
fn entries(yaml: &str, first_line: usize) -> Result<Vec<Entry>, ParseError> {
    let invalid = |line: usize, reason: &str| ParseError::InvalidYaml {
        line: first_line + line.saturating_sub(1),
        reason: reason.to_string(),
    };
    let docs = YamlLoader::load_from_str(yaml).map_err(|e| invalid(e.marker().line(), e.info()))?;
    let map = match docs.as_slice() {
        [] | [Yaml::Null | Yaml::BadValue] => return Ok(Vec::new()),
        [Yaml::Hash(map)] => map,
        _ => return Err(invalid(1, "expected one mapping")),
    };
    let mut entries = Vec::with_capacity(map.len());
    let mut names = std::collections::HashSet::with_capacity(map.len());
    for (key, value) in map {
        // Changesets reads a scalar key as its JavaScript string, so `42: patch` names package `42`.
        let name = match key {
            Yaml::String(text) | Yaml::Real(text) => text.clone(),
            Yaml::Integer(number) => number.to_string(),
            Yaml::Boolean(flag) => flag.to_string(),
            _ => String::new(),
        };
        if name.is_empty() {
            return Err(ParseError::InvalidName { found: describe(key) });
        }
        if !names.insert(name.clone()) {
            return Err(invalid(1, &format!("package {name:?} is named twice")));
        }
        let name = name.as_str();
        if name == METADATA_KEY {
            if !matches!(value, Yaml::Hash(_) | Yaml::Array(_)) {
                return Err(ParseError::InvalidMetadata);
            }
            continue;
        }
        let severity = Severity::ALL
            .into_iter()
            .find(|severity| value.as_str() == Some(&severity.to_string()))
            .ok_or_else(|| ParseError::InvalidSeverity {
                name: name.to_string(),
                found: describe(value),
            })?;
        entries.push(Entry {
            name: name.to_string(),
            severity,
        });
    }
    Ok(entries)
}

/// A YAML string quoted, any other value as YAML-rust shows it.
fn describe(value: &Yaml) -> String {
    value
        .as_str()
        .map_or_else(|| format!("{value:?}"), |text| format!("{text:?}"))
}

/// Serializes a [`Changeset`] back to `.changeset/*.md` bytes.
///
/// Names are quoted only when necessary. Severities are always written lowercase. Output
/// always uses `\n` line endings and ends with a single trailing newline after the summary.
/// An empty changeset (no entries, no summary) writes as `---\n---\n\n`.
///
/// Every entry reads back through [`parse_changeset`] with the same name and severity, and the
/// summary reads back as written here (trimmed, LF line ends); a name that cannot is refused.
pub fn write_changeset(changeset: &Changeset) -> Result<String, WriteError> {
    if changeset.summary.trim().is_empty() && !changeset.entries.is_empty() {
        return Err(WriteError::EmptySummary);
    }
    let mut out = String::from("---\n");
    let mut written = std::collections::HashSet::with_capacity(changeset.entries.len());
    for (index, entry) in changeset.entries.iter().enumerate() {
        if entry.name.is_empty() {
            return Err(WriteError::EmptyName { index });
        }
        // Bare only when it reads back as this name (`null` does not); the reader rejects a repeated name.
        let bare = (!needs_quoting(&entry.name)).then(|| format!("{}: {}", entry.name, entry.severity));
        let quoted = format!("\"{}\": {}", entry.name, entry.severity);
        let representable = !entry.name.contains(['"', '\r', '\n'])
            && entry.name != METADATA_KEY
            && written.insert(entry.name.as_str());
        let line = representable
            .then(|| {
                let reads_back = |line: &String| entries(line, 1).is_ok_and(|read| read == [entry.clone()]);
                bare.into_iter().chain([quoted]).find(reads_back)
            })
            .flatten();
        let Some(line) = line else {
            return Err(WriteError::NameNotRepresentable {
                index,
                name: entry.name.clone(),
            });
        };
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str("---\n");
    let summary = lf_line_ends(&changeset.summary);
    let summary = summary.trim();
    if !summary.is_empty() {
        out.push('\n');
        out.push_str(summary);
    }
    out.push('\n');
    Ok(out)
}

/// Quoted only when necessary on write. Conservative by construction — over-quoting is
/// lossless, under-quoting corrupts output, so every character class that could make a bare
/// scalar ambiguous or YAML-invalid triggers quoting.
fn needs_quoting(name: &str) -> bool {
    let Some(first) = name.chars().next() else {
        return true; // empty name — write_changeset rejects this separately
    };
    matches!(
        first,
        '@' | '`'
            | '"'
            | '\''
            | '&'
            | '*'
            | '!'
            | '|'
            | '>'
            | '%'
            | '#'
            | '-'
            | '?'
            | ':'
            | ','
            | '['
            | ']'
            | '{'
            | '}'
    ) || first.is_whitespace()
        // Boundary whitespace of any kind is quoted, never left to YAML's trimming.
        || name.ends_with(char::is_whitespace)
        || name.contains(':')
        || name.contains('#')
}
