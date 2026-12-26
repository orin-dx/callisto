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
        use crate::conventional::{fetch_commits, parse_commit, raw_severity_of, InferenceWindow, ParsedCommit};

        let mut by_bound: BTreeMap<Option<&CommitSha>, Vec<usize>> = BTreeMap::new();
        for (index, window) in windows.iter().enumerate() {
            by_bound.entry(window.since.as_ref()).or_default().push(index);
        }

        let mut outcomes = vec![None; windows.len()];
        let all_specs: Vec<Vec<PathBuf>> = windows.iter().map(|w| w.pathspecs.clone()).collect();
        let union: Vec<PathBuf> = if all_specs.iter().any(Vec::is_empty) {
            Vec::new()
        } else {
            all_specs
                .iter()
                .flatten()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };

        type BoundCommits = (Vec<usize>, Vec<(ParsedCommit, Vec<PathBuf>)>);
        // One bound runs the single-process path; multiple distinct tag commits batch into two processes total.
        let batched: Vec<BoundCommits> = if by_bound.len() <= 1 {
            let mut out = Vec::with_capacity(by_bound.len());
            for (since, members) in by_bound {
                let bound = since.map_or(InferenceWindow::FullHistory, |sha| {
                    InferenceWindow::SinceCommit(sha.clone())
                });
                let commits = fetch_commits(git, &bound, &union)?;
                out.push((members, commits));
            }
            out
        } else {
            let bounds: Vec<(Option<&str>, Vec<usize>)> = by_bound
                .into_iter()
                .map(|(since, members)| (since.map(CommitSha::as_str), members))
                .collect();
            let refs: Vec<Option<&str>> = bounds.iter().map(|(since, _)| *since).collect();
            let raw_batches = git.commits_since_many(&refs, &union)?;
            let mut parsed_cache: std::collections::HashMap<CommitSha, ParsedCommit> = std::collections::HashMap::new();
            bounds
                .into_iter()
                .zip(raw_batches)
                .map(|((_, members), commits)| {
                    let parsed = commits
                        .into_iter()
                        .map(|c| {
                            let parsed = parsed_cache
                                .entry(c.sha.clone())
                                .or_insert_with(|| {
                                    let message = match c.body {
                                        Some(body) => format!("{}\n\n{}", c.summary, body),
                                        None => c.summary,
                                    };
                                    parse_commit(c.sha, &message)
                                })
                                .clone();
                            (parsed, c.files)
                        })
                        .collect();
                    (members, parsed)
                })
                .collect()
        };

        for (members, commits) in batched {
            let specs: Vec<Vec<PathBuf>> = members.iter().map(|&i| windows[i].pathspecs.clone()).collect();
            let owners = crate::changed::SpecIndex::new(&specs);
            let mut by_member: Vec<Vec<ParsedCommit>> = vec![Vec::new(); members.len()];
            for (commit, files) in commits {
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
