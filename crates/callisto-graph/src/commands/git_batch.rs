//! Maps [`callisto_model::vcs::GitAccess::read_blobs_batch`] into `GraphError::ReleaseCommand` (E164).

pub(crate) use callisto_model::vcs::BatchBlob;
use callisto_model::vcs::{BatchBlobError, GitAccess};

use super::release_decision::{command_malformed_output, command_non_zero_exit};
use crate::GraphError;

/// Issues one `git cat-file --batch` for `objects` (`<rev>:<path>`) and returns each result in request order.
pub(crate) fn batch_blobs(git: &GitAccess<'_>, objects: &[String]) -> Result<Vec<BatchBlob>, GraphError> {
    const BATCH_ARGS: [&str; 2] = ["cat-file", "--batch"];
    git.read_blobs_batch(objects).map_err(|error| match error {
        BatchBlobError::Command(source) => GraphError::Command(source),
        BatchBlobError::NonZeroExit { output } => command_non_zero_exit("git", &BATCH_ARGS, &output),
        BatchBlobError::MalformedOutput { detail } => command_malformed_output("git", &BATCH_ARGS, detail),
    })
}

#[cfg(test)]
mod tests;
