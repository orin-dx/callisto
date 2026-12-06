use std::path::PathBuf;

use callisto_model::{CommitSha, CommitWalker};

use crate::conventional::{parse_commit, ConventionalError, ParsedCommit};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InferenceWindow {
    SinceCommit(CommitSha),
    FullHistory,
}

/// Fetches commits reachable from `HEAD` (down to `window`'s lower bound,
/// exclusive) once per path set, keeping for each set those touching at
/// least one of its paths, and parses each one as a conventional commit.
///
/// Sourcing the history is entirely `walker`'s business. This crate names
/// only the Layer 1 [`CommitWalker`] contract, so it links against no VCS
/// engine at all: callers hand it `callisto_model::vcs::GitAccess` or a test double.
pub fn fetch_commits(
    walker: &dyn CommitWalker,
    window: &InferenceWindow,
    path_sets: &[&[PathBuf]],
) -> Result<Vec<Vec<ParsedCommit>>, ConventionalError> {
    let since_ref = match window {
        InferenceWindow::SinceCommit(sha) => Some(sha.as_str().to_string()),
        InferenceWindow::FullHistory => None,
    };

    let by_set = walker.commits_since(since_ref.as_deref(), path_sets)?;

    Ok(by_set
        .into_iter()
        .map(|commits| {
            commits
                .into_iter()
                .map(|c| {
                    let message = match c.body {
                        Some(body) => format!("{}\n\n{}", c.summary, body),
                        None => c.summary,
                    };
                    parse_commit(c.sha, &message)
                })
                .collect()
        })
        .collect())
}

#[cfg(test)]
mod tests;
