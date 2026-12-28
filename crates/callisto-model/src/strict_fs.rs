//! Reads that tell "not there" from "could not look".
//!
//! `Path::exists` and `read_to_string(..).ok()` answer "absent" for a permission error, invalid UTF-8 or a loop. Code
//! that decides what a release contains must not take those for a missing file.

use std::io;
use std::path::Path;

/// The text of `path`, or `None` only when it does not exist. A permission error, a directory or invalid UTF-8 is an error.
///
/// # Errors
///
/// Any I/O error other than the file being absent.
pub fn read_optional(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if is_absent(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Nothing at the path, or a regular file where a parent directory should be: either way the path holds nothing.
fn is_absent(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Whether `path` exists. A parent that cannot be searched is an error, not `false`.
///
/// # Errors
///
/// Any I/O error other than the path being absent.
pub fn exists(path: &Path) -> io::Result<bool> {
    match path.try_exists() {
        Err(error) if is_absent(&error) => Ok(false),
        result => result,
    }
}

/// Removes a leading UTF-8 byte order mark (`U+FEFF`), if present.
pub fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{FEFF}').unwrap_or(text)
}

#[cfg(test)]
mod tests;
