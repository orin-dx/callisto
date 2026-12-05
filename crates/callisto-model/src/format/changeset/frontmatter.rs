use super::Entry;
use crate::{Severity, SeverityParseError};

/// The name half of one frontmatter line, before severity resolution.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NameToken<'a> {
    Bare(&'a str),
    /// Owned because a quoted name's content is copied out from between the delimiting
    /// quotes, independent of any surrounding text.
    Quoted(String),
}

/// Line-relative failure — the caller (`parse_changeset`) attaches the absolute line number
/// and promotes this into the corresponding `ParseError` variant.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LineError {
    UnclosedQuotedName,
    AmbiguousNameQuoting {
        raw: String,
    },
    MissingSeparator {
        raw: String,
    },
    EmptyName,
    /// Carries the already-resolved name — `parse_entry_line` is the only place that has it
    /// in scope when severity parsing fails, and `ParseError::InvalidSeverity` needs
    /// it to construct a useful message.
    InvalidSeverity {
        name: String,
        source: SeverityParseError,
    },
    MetadataNotMapping,
}

/// Splits one frontmatter line into its name token and the unparsed
/// remainder (starting at `:`). It unquotes before splitting on `:`, not after.
///
/// **Quoted** name: the closing `"` is located by scanning for the
/// matching delimiter -- never by searching for `:` -- before the
/// remainder is inspected. A name containing `:` itself (Maven's
/// `groupId:artifactId`) is never mis-split, since the separator search
/// only runs on the remainder *after* the name's boundary is resolved by
/// quote-matching.
///
/// **Bare** name: nothing to unquote, so `rsplit_once(':')` applies
/// directly to the whole line.
pub(crate) fn split_name_and_rest(line: &str) -> Result<(NameToken<'_>, &str), LineError> {
    let trimmed = line.trim_start();
    if let Some(after_quote) = trimmed.strip_prefix('"') {
        let end = after_quote.find('"').ok_or(LineError::UnclosedQuotedName)?;
        let name = &after_quote[..end];
        let rest = after_quote[end + 1..].trim_start();
        let rest = rest
            .strip_prefix(':')
            .ok_or_else(|| LineError::AmbiguousNameQuoting { raw: line.to_string() })?;
        Ok((NameToken::Quoted(name.to_string()), rest))
    } else {
        let (name, rest) = trimmed
            .rsplit_once(':')
            .ok_or_else(|| LineError::MissingSeparator { raw: line.to_string() })?;
        Ok((NameToken::Bare(name.trim_end()), rest))
    }
}

/// Parses one frontmatter line (already known non-blank, non-`#`-comment) into an [`Entry`], or `None` when it opens
/// the reserved `_` metadata mapping.
pub(crate) fn parse_entry_line(line: &str) -> Result<Option<Entry>, LineError> {
    if let Some(value) = metadata_value(line) {
        // A block mapping (its children follow, indented) or an inline `{ ... }` mapping.
        let value = value.trim();
        return if value.is_empty() || value.starts_with(['#', '{']) {
            Ok(None)
        } else {
            Err(LineError::MetadataNotMapping)
        };
    }
    let (token, rest) = split_name_and_rest(line)?;
    let name = match token {
        NameToken::Bare(s) => s.to_string(),
        NameToken::Quoted(s) => s,
    };
    if name.is_empty() {
        return Err(LineError::EmptyName);
    }
    let severity = rest
        .trim()
        .parse::<Severity>()
        .map_err(|source| LineError::InvalidSeverity {
            name: name.clone(),
            source,
        })?;
    Ok(Some(Entry { name, severity }))
}

/// The text after `_:` or `"_":`, the key Changesets reserves for metadata; `None` for any other key.
fn metadata_value(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let key_rest = trimmed.strip_prefix("\"_\"").or_else(|| trimmed.strip_prefix('_'))?;
    let value = key_rest.trim_start().strip_prefix(':')?;
    (value.is_empty() || value.starts_with(char::is_whitespace)).then_some(value)
}

/// Quoted only when necessary on write. Conservative by construction — over-quoting is
/// lossless, under-quoting corrupts output, so every character class that could make a bare
/// scalar ambiguous or YAML-invalid triggers quoting.
pub(crate) fn needs_quoting(name: &str) -> bool {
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
        // The reader trims every Unicode whitespace character (tab, NBSP, ...) from a bare name.
        || name.ends_with(char::is_whitespace)
        || name.contains(':')
        || name.contains('#')
}

#[cfg(test)]
mod tests;
