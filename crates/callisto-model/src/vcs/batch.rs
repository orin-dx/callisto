//! Wire-protocol parser for `git cat-file --batch`, returning blobs in request order and failing closed on framing errors.

use crate::{CommandError, CommandOutput};

/// One object's content as reported by `git cat-file --batch`, for a single requested `<rev>:<path>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchBlob {
    /// The path resolved to a blob at the queried revision; this is its raw UTF-8 content.
    Blob(String),
    /// The path did not exist at the queried revision.
    Missing,
}

/// Failure from reading or parsing a `git cat-file --batch` response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BatchBlobError {
    Command(CommandError),
    NonZeroExit { output: CommandOutput },
    MalformedOutput { detail: String },
}

impl From<CommandError> for BatchBlobError {
    fn from(error: CommandError) -> Self {
        Self::Command(error)
    }
}

/// Parses `git cat-file --batch` stdout for `objects`, matching each response against its requested spec and failing
/// closed on any framing ambiguity, non-blob object, out-of-bounds/non-UTF-8 size, or trailing data.
pub(crate) fn parse_batch_blobs(stdout: &str, objects: &[String]) -> Result<Vec<BatchBlob>, BatchBlobError> {
    let malformed = |detail: String| BatchBlobError::MalformedOutput { detail };
    let mut rest = stdout;
    let mut results = Vec::with_capacity(objects.len());

    for object in objects {
        let (header, after_header) = rest
            .split_once('\n')
            .ok_or_else(|| malformed(format!("truncated response: missing header line for `{object}`")))?;

        if header == format!("{object} missing") {
            results.push(BatchBlob::Missing);
            rest = after_header;
            continue;
        }
        if header == format!("{object} ambiguous") {
            return Err(malformed(format!("object `{object}` is ambiguous")));
        }

        let mut fields = header.split(' ');
        let sha = fields
            .next()
            .ok_or_else(|| malformed(format!("header for `{object}` is missing its sha field: `{header}`")))?;
        let object_type = fields
            .next()
            .ok_or_else(|| malformed(format!("header for `{object}` is missing its type field: `{header}`")))?;
        let size_field = fields
            .next()
            .ok_or_else(|| malformed(format!("header for `{object}` is missing its size field: `{header}`")))?;
        if fields.next().is_some() {
            return Err(malformed(format!(
                "header for `{object}` has more than three fields: `{header}`"
            )));
        }
        if sha.is_empty() || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(malformed(format!(
                "header for `{object}` reports a non-hex sha: `{sha}`"
            )));
        }
        if object_type != "blob" {
            return Err(malformed(format!(
                "object `{object}` resolved to a `{object_type}`, not a blob"
            )));
        }
        let size: usize = size_field.parse().map_err(|error| {
            malformed(format!(
                "header for `{object}` has a non-numeric size `{size_field}`: {error}"
            ))
        })?;

        if size > after_header.len() {
            return Err(malformed(format!(
                "object `{object}` declares size {size}, exceeding the remaining response"
            )));
        }
        // Byte-indexed `.get(..size)` fails closed if `size` lands inside a multi-byte UTF-8 character.
        let content = after_header.get(..size).ok_or_else(|| {
            malformed(format!(
                "object `{object}` declares size {size} that does not land on a UTF-8 boundary"
            ))
        })?;
        let remainder = &after_header[size..];
        if remainder.as_bytes().first() != Some(&b'\n') {
            return Err(malformed(format!(
                "object `{object}` content is not followed by the expected newline separator"
            )));
        }
        results.push(BatchBlob::Blob(content.to_string()));
        rest = &remainder[1..];
    }

    if !rest.is_empty() {
        return Err(malformed(
            "response contained more data than the requested objects account for".to_string(),
        ));
    }

    Ok(results)
}
