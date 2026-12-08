use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use callisto_model::vcs::GitAccess;
use callisto_model::{CommitSha, Severity, Version};

use crate::config::PreMajorInferencePolicy;
use crate::error::GraphError;

pub trait SeverityInference: Send + Sync {
    /// One outcome per window, in the same order. `git` is the caller's already-discovered [`GitAccess`] (e.g.
    /// `aggregate()`'s own parameter, itself `Workspace`-shared): an impl that needs commit history must use it rather
    /// than discover its own, and reads history once per distinct lower bound, however many windows share it.
    fn infer(
        &self,
        git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError>;

    /// Whether `infer` reads commit history, so a shallow clone would silently shorten its window. Asked only when
    /// [`Self::is_active`].
    fn requires_full_history(&self) -> bool {
        true
    }

    /// Whether inference runs at all: when it doesn't, its window is not worked out and `infer` is not called.
    fn is_active(&self) -> bool {
        true
    }
}

/// One package's inference window.
pub struct InferenceWindowSpec {
    pub pathspecs: Vec<PathBuf>,
    pub since: Option<CommitSha>,
    pub current_version: Version,
    pub has_prior_release: bool,
    pub policy: PreMajorInferencePolicy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InferenceOutcome {
    pub severity: Severity,
    pub commit_count: usize,
    pub remapped: bool,
    pub commits: Vec<(CommitSha, String)>,
}

pub struct NoInference;

impl SeverityInference for NoInference {
    fn infer(
        &self,
        _git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        Ok(vec![None; windows.len()])
    }

    fn requires_full_history(&self) -> bool {
        false
    }

    fn is_active(&self) -> bool {
        false
    }
}

/// The shipped impl: conventional commits read through the caller's [`GitAccess`], one walk per distinct lower bound.
pub struct CommitInference;

impl SeverityInference for CommitInference {
    fn infer(
        &self,
        git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        use crate::conventional::{fetch_commits, raw_severity_of, InferenceWindow, ParsedCommit};

        let mut by_bound: BTreeMap<Option<&CommitSha>, Vec<usize>> = BTreeMap::new();
        for (index, window) in windows.iter().enumerate() {
            by_bound.entry(window.since.as_ref()).or_default().push(index);
        }

        let mut outcomes = vec![None; windows.len()];
        for (since, members) in by_bound {
            let bound = since.map_or(InferenceWindow::FullHistory, |sha| {
                InferenceWindow::SinceCommit(sha.clone())
            });
            let specs: Vec<Vec<PathBuf>> = members.iter().map(|&i| windows[i].pathspecs.clone()).collect();
            // An empty spec keeps every commit, so the walk is unfiltered.
            let union: BTreeSet<PathBuf> = if specs.iter().any(Vec::is_empty) {
                BTreeSet::new()
            } else {
                specs.iter().flatten().cloned().collect()
            };
            let union: Vec<PathBuf> = union.into_iter().collect();
            let owners = crate::changed::SpecIndex::new(&specs);
            let mut by_member: Vec<Vec<ParsedCommit>> = vec![Vec::new(); members.len()];
            // `conventional` takes any `callisto_model::CommitWalker` and never names a VCS crate.
            for (commit, files) in fetch_commits(git, &bound, &union)? {
                let mut touched: Vec<bool> = specs.iter().map(Vec::is_empty).collect();
                for file in &files {
                    owners.owners_of(file, |member| touched[member] = true);
                }
                for (member, _) in touched.iter().enumerate().filter(|(_, touched)| **touched) {
                    by_member[member].push(commit.clone());
                }
            }
            for (index, commits) in members.into_iter().zip(by_member) {
                if commits.is_empty() {
                    continue;
                }
                let window = &windows[index];
                let raw = commits.iter().map(raw_severity_of).max().unwrap_or(Severity::None);
                let (severity, remapped) = crate::aggregate::apply_pre_major(
                    raw,
                    window.policy,
                    &window.current_version,
                    window.has_prior_release,
                );
                outcomes[index] = Some(InferenceOutcome {
                    severity,
                    commit_count: commits.len(),
                    remapped,
                    commits: commits
                        .into_iter()
                        .map(|c| (c.sha().clone(), c.subject().to_string()))
                        .collect(),
                });
            }
        }
        Ok(outcomes)
    }
}

#[cfg(test)]
mod tests;
