use crate::changelog::markdown::Fences;
use std::fs;
use std::path::Path;

use callisto_model::{ApplyPermit, Version};

use crate::changelog::ChangelogError;

/// Computes the updated changelog text after prepending `rendered` for `display_name`
/// to `existing` (`None` when the file does not exist yet). Returns `None` when the
/// version heading is already present and the file should stay unchanged.
pub fn prepend_text(existing: Option<&str>, display_name: &str, rendered: &str) -> Option<String> {
    let fallback;
    let existing = match existing {
        Some(text) => text,
        None => {
            fallback = format!("# {display_name}\n\n");
            fallback.as_str()
        }
    };

    // Normalise CRLF → LF so the prefix patterns always match, then restore
    // the original line endings on the way out if the file used CRLF.
    let had_crlf = existing.contains("\r\n");
    let (bom, existing) = match existing.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", existing),
    };
    let normalised = if had_crlf {
        existing.replace("\r\n", "\n")
    } else {
        existing.to_owned()
    };

    // A rerun must not duplicate a version heading: skip the write when it already exists. The heading is the
    // first line of `rendered` (e.g. "## 1.0.0").
    let version_heading = rendered.lines().next().unwrap_or("").trim();
    if !version_heading.is_empty() && has_heading(&normalised, version_heading) {
        return None;
    }

    // The package title is the one H1, so a leading title of any wording gives way to it. Front matter stays on top.
    let (front, body) = split_front_matter(&normalised);
    let rest = strip_leading_title(body);

    let mut new_content = String::from(bom);
    new_content.push_str(front);
    if !front.is_empty() && !front.ends_with('\n') {
        new_content.push('\n');
    }
    new_content.push_str(&format!("# {display_name}\n\n"));
    new_content.push_str(rendered);
    if !rendered.ends_with('\n') {
        new_content.push('\n');
    }
    new_content.push('\n');
    new_content.push_str(rest);

    if had_crlf {
        new_content = new_content.replace('\n', "\r\n");
    }

    Some(new_content)
}

/// Prepend a rendered changelog entry for `display_name` to the
/// changelog file at `changelog_path` (relative to `root`).
///
/// # Concurrency
///
/// **Not safe for concurrent calls on the same `path`.** Reads existing
/// content then writes atomically, but a second concurrent call could
/// read stale content between those two points. Callers must ensure
/// sequential access per changelog file -- if this ever moves to
/// parallel `apply`, add a per-path lock before removing this note.
pub fn prepend(
    root: &Path,
    changelog_path: &Path,
    display_name: &str,
    rendered: &str,
    permit: &ApplyPermit,
) -> Result<(), ChangelogError> {
    let full_path = root.join(changelog_path);
    if let Some(parent) = full_path.parent() {
        fs::create_dir_all(parent).map_err(|e| ChangelogError::WriteFailed {
            path: changelog_path.to_path_buf(),
            message: e.to_string(),
        })?;
    }

    let existing = callisto_model::strict_fs::read_optional(&full_path).map_err(|e| ChangelogError::ReadFailed {
        path: changelog_path.to_path_buf(),
        message: e.to_string(),
    })?;

    let Some(new_content) = prepend_text(existing.as_deref(), display_name, rendered) else {
        return Ok(());
    };

    callisto_model::atomic::atomic_write(&full_path, &new_content, permit).map_err(|e| ChangelogError::WriteFailed {
        path: changelog_path.to_path_buf(),
        message: e.to_string(),
    })
}

/// Whether `heading` starts a line of `text` outside a fenced code block. An indented line or a line in a code
/// example only mentions the heading.
pub(in crate::changelog) fn has_heading(text: &str, heading: &str) -> bool {
    let mut fences = Fences::default();
    text.lines()
        .any(|line| !fences.is_code(line) && line.trim_end() == heading)
}

/// The leading `---` front matter block, if any, and the text after it.
fn split_front_matter(text: &str) -> (&str, &str) {
    let Some(after_open) = text.strip_prefix("---\n") else {
        return ("", text);
    };
    let mut end = 0;
    for line in after_open.split_inclusive('\n') {
        end += line.len();
        if line.trim_end() == "---" {
            let after = &after_open[end..];
            let blank = after.len() - after.trim_start_matches('\n').len();
            return text.split_at("---\n".len() + end + blank);
        }
    }
    ("", text)
}

/// The text after a leading `# title` line and the blank line below it; all of `text` when it has no title.
fn strip_leading_title(text: &str) -> &str {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    if first.starts_with("# ") {
        rest.strip_prefix('\n').unwrap_or(rest)
    } else {
        text
    }
}

/// The trimmed `## {version}` section body, empty when the heading has no content;
/// `None` only when the heading is absent.
pub fn find_section<'a>(changelog: &'a str, version: &Version) -> Option<&'a str> {
    let changelog = changelog.strip_prefix('\u{FEFF}').unwrap_or(changelog);
    let target_heading = format!("## {}", version.render());
    let mut start_byte = None;
    let mut fences = Fences::default();

    let mut offset = 0;
    for line in changelog.split_inclusive('\n') {
        let in_code = fences.is_code(line);
        let trimmed = line.trim_end();
        if !in_code && trimmed == target_heading {
            start_byte = Some(offset + line.len());
            break;
        }
        offset += line.len();
    }

    let start = start_byte?;
    let slice_after = &changelog[start.min(changelog.len())..];

    let mut end = slice_after.len();
    let mut line_offset = 0;
    let mut fences = Fences::default();

    for line in slice_after.split_inclusive('\n') {
        let in_code = fences.is_code(line);
        // The sections Callisto writes start at column 0; a heading-like line in a summary is indented under its bullet.
        let heading = line.starts_with("## ") || line.starts_with("# ");
        if !in_code && heading {
            end = line_offset;
            break;
        }
        line_offset += line.len();
    }

    Some(slice_after[..end.min(slice_after.len())].trim())
}

#[cfg(test)]
mod tests;
