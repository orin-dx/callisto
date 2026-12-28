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
    Ok(changeset_prs(&additions, changesets_dir))
}

/// The pull request number in a commit subject: `Merge pull request #12 from ...` or `Title (#12)`.
fn pull_request_of(subject: &str) -> Option<u64> {
    if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        return rest.split_whitespace().next()?.parse().ok();
    }
    let tail = subject.trim_end().strip_suffix(')')?;
    tail.rsplit_once("(#")?.1.parse().ok()
}

/// The changeset id for a direct `.md` child of `changesets_dir`, excluding `README.md`.
fn direct_changeset_id(path: &Path, changesets_dir: &Path) -> Option<String> {
    let dir = if changesets_dir == Path::new(".") {
        Path::new("")
    } else {
        changesets_dir
    };
    let inside = path.strip_prefix(dir).ok()?;
    if inside.components().count() != 1 {
        return None;
    }
    if inside.file_name().and_then(|name| name.to_str()) == Some("README.md") {
        return None;
    }
    if inside.extension().is_none_or(|ext| ext != "md") {
        return None;
    }
    inside.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned)
}

fn changeset_prs(log: &[FirstParentAddition], changesets_dir: &Path) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    for entry in log {
        let Some(pr) = pull_request_of(&entry.subject) else {
            continue;
        };
        for path in &entry.files {
            // The log is newest first and a released changeset's name can be reused: the first addition seen wins.
            if let Some(id) = direct_changeset_id(path, changesets_dir) {
                found.entry(id).or_insert(pr);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;
