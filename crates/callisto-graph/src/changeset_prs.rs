//! Which pull request added each changeset, read from the merge commits on the current branch.

use std::collections::BTreeMap;
use std::path::Path;

use callisto_model::vcs::{FirstParentAddition, GitAccess};

use crate::error::GraphError;

/// Changeset file name to the number of the pull request that added it. One `git log`, however many changesets there
/// are. A changeset whose commit subject names no pull request is left out.
pub fn changeset_pull_requests(
    git: &GitAccess<'_>,
    changesets_dir: &Path,
) -> Result<BTreeMap<String, u64>, GraphError> {
    // A Changesets v3 pre cycle's archive gains notes in version commits; their pull request is not the author's.
    let archive = changesets_dir.join("pre");
    let additions = git.first_parent_additions(changesets_dir, Some(&archive))?;
    Ok(changeset_prs(&additions))
}

/// The pull request number in a commit subject: `Merge pull request #12 from ...` or `Title (#12)`.
fn pull_request_of(subject: &str) -> Option<u64> {
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        return rest.split_whitespace().next()?.parse().ok();
    }
    let tail = subject.trim_end().strip_suffix(')')?;
    tail.rsplit_once("(#")?.1.parse().ok()
}

fn changeset_prs(log: &[FirstParentAddition]) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    for entry in log {
        let Some(pr) = pull_request_of(&entry.subject) else {
            continue;
        };
        for path in &entry.files {
            // A changeset is known by its id, the file name without `.md`. The log is newest first and a released
            // changeset's name can be reused, so the first addition seen is the file that exists now.
            if let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) {
                found.entry(id.to_owned()).or_insert(pr);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;
