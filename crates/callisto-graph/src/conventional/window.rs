use std::path::PathBuf;

use callisto_model::{CommitSha, CommitWalker};

use crate::conventional::{parse_commit, ConventionalError, ParsedCommit};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InferenceWindow {
    SinceCommit(CommitSha),
    FullHistory,
}

/// Fetches commits reachable from `HEAD` (down to `window`'s lower bound,
/// exclusive), scoped to those touching at least one of `pathspecs`, and
/// parses each one as a conventional commit, kept beside the files it changed.
///
/// Sourcing the history is entirely `walker`'s business. This crate names
/// only the Layer 1 [`CommitWalker`] contract, so it links against no VCS
/// engine at all: callers hand it `callisto_model::vcs::GitAccess` or a test double.
pub fn fetch_commits(
    walker: &dyn CommitWalker,
    window: &InferenceWindow,
    pathspecs: &[PathBuf],
) -> Result<Vec<(ParsedCommit, Vec<PathBuf>)>, ConventionalError> {
    let since_ref = match window {
        InferenceWindow::SinceCommit(sha) => Some(sha.as_str().to_string()),
        InferenceWindow::FullHistory => None,
    };

    let commits = walker.commits_since(since_ref.as_deref(), pathspecs)?;

    Ok(commits
        .into_iter()
        .map(|c| {
            let message = match c.body {
                Some(body) => format!("{}\n\n{}", c.summary, body),
                None => c.summary,
            };
            (parse_commit(c.sha, &message), c.files)
        })
        .collect())
}

#[cfg(test)]
mod tests;
