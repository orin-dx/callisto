use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::changelog::{ChangeSource, ChangelogEntry, ChangelogInput, ChangelogLayout, ChangelogStyle};
use callisto_manifests::{open, OpenContext};
use callisto_model::{BumpReason, CommandRunner, GroupKind, ManifestRole, Severity};

use crate::aggregate::aggregate;
use crate::cascade::{run_cascade, CascadeInput};
use crate::commands::escalate;
use crate::commands::git_batch::{batch_blobs, BatchBlob};
use crate::config::groups::{GroupMember, GroupMemberKind};
use crate::error::GraphError;
use crate::infer::SeverityInference;
use crate::plan::{PlannedBump, PlatformWrite, VersionPlan, VersionWriteTarget};
use crate::resolver::DependencyResolver;
use crate::Workspace;

#[derive(Clone, Debug, Default)]
pub struct VersionOptions {
    pub strict: bool,
    pub allow_empty_changesets: bool,
}

fn map_reason_to_change_source(
    reason: &BumpReason,
    id: &callisto_model::PackageId,
    to: &callisto_model::Version,
    outcome: &crate::cascade::CascadeOutcome,
    agg: &crate::aggregate::Aggregation,
) -> Option<ChangeSource> {
    match reason {
        BumpReason::FixedGroupUnion { group } => Some(ChangeSource::GroupUnion {
            group: group.clone(),
            kind: GroupKind::Fixed,
        }),
        BumpReason::LinkedGroupUnion { group } => Some(ChangeSource::GroupUnion {
            group: group.clone(),
            kind: GroupKind::Linked,
        }),
        // Listed from `CascadeOutcome::dependency_updates`, which covers every bumped dependency, not just the first.
        BumpReason::Cascade { .. } => None,
        BumpReason::PeerEscalation { via, .. } => {
            let dep_to = outcome
                .targets
                .get(via)
                .map_or_else(|| to.clone(), |t| t.version().clone());
            Some(ChangeSource::PeerEscalation {
                dependency: via.clone(),
                to: dep_to,
            })
        }
        BumpReason::Inference { commits, .. } => match agg.inference_commits.get(id).and_then(|c| c.first()) {
            Some((sha, subject)) => Some(ChangeSource::Commit {
                sha: sha.clone(),
                subject: subject.clone(),
            }),
            None => Some(ChangeSource::Synthetic {
                summary: format!("Inferred version bump ({commits} commit(s))"),
            }),
        },
        _ => None,
    }
}

/// One "Dependency updates" entry per bumped dependency `id` was updated for, at the version it actually reached.
fn dependency_update_entries(
    id: &callisto_model::PackageId,
    severity: Severity,
    outcome: &crate::cascade::CascadeOutcome,
) -> Vec<ChangelogEntry> {
    let Some(updates) = outcome.dependency_updates.get(id) else {
        return Vec::new();
    };
    updates
        .iter()
        .filter_map(|(dependency, dep_kind)| {
            let to = outcome.targets.get(dependency)?.version().clone();
            Some(ChangelogEntry {
                severity,
                source: ChangeSource::DependencyUpdate {
                    dependency: dependency.clone(),
                    dep_kind: *dep_kind,
                    to,
                },
            })
        })
        .collect()
}

/// `reference` as a URL path segment. A tag template may use `#`, `?` or `%`, which would turn the rest of the compare
/// range into a fragment or a query; `/`, `@`, `+` and `:` are fine in a path and git refs use them.
fn encode_ref(reference: &str) -> String {
    reference.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-._~/@+:".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
        out
    })
}

/// The header facts for `id`'s section. A compare link needs a known repository and a tag on the previous version.
#[expect(
    clippy::too_many_arguments,
    reason = "pure section-style assembly from precomputed plan facts"
)]
fn changelog_style<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    repository: Option<&callisto_model::GitHubRepository>,
    tags: &crate::TagIndex,
    id: &callisto_model::PackageId,
    from: &callisto_model::Version,
    to: &callisto_model::Version,
    date: Option<&str>,
    changeset_prs: &BTreeMap<String, u64>,
) -> ChangelogStyle {
    let compare_url = repository
        .zip(crate::commands::release_decision::tag_of_version(tags, id, from))
        .map(|(repository, previous)| {
            let next = tags.template(id).render(to);
            format!(
                "https://github.com/{}/compare/{}...{}",
                repository.as_slug(),
                encode_ref(&previous.to_string()),
                encode_ref(&next.to_string())
            )
        });
    ChangelogStyle {
        layout: ws.config.changelog_layout,
        date: date.map(str::to_owned),
        compare_url,
        repository: repository.map(|repo| repo.as_slug().to_owned()),
        changeset_prs: changeset_prs.clone(),
    }
}

/// `plan_version` with changelog sections dated `date` (`YYYY-MM-DD`); `None` leaves the date off.
pub fn plan_version<R: CommandRunner, D: DependencyResolver, I: SeverityInference>(
    ws: &Workspace<'_, R, D>,
    inference: &I,
    opts: &VersionOptions,
) -> Result<VersionPlan, GraphError> {
    plan_version_dated(ws, inference, opts, None)
}

/// `pre.json` as written, read and parsed but with no key resolved against Git history, and its text.
pub(crate) fn read_pre_json<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
) -> Result<Option<(callisto_model::format::PreState, String)>, GraphError> {
    let pre_path = ws.root.join(ws.config.pre_json_path());
    let pre_text = callisto_model::strict_fs::read_optional(&pre_path).map_err(|e| GraphError::PreJsonRead {
        path: pre_path.clone(),
        message: e.to_string(),
    })?;
    let Some(text) = pre_text else {
        return Ok(None);
    };
    let state = callisto_model::format::parse_pre_json(&text).map_err(GraphError::PreJson)?;
    Ok(Some((state, text)))
}

/// `pre.json`, resolved against the workspace, and its text as read.
fn read_pre_state<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
) -> Result<(Option<callisto_model::format::PreState>, Option<String>), GraphError> {
    let Some((state, text)) = read_pre_json(ws)? else {
        return Ok((None, None));
    };
    let state = ws.resolve_pre_state_from_json(state, &text)?;
    Ok((Some(state), Some(text)))
}

/// Whether the changesets outside a prerelease cycle bump nothing, decided before any version-only check runs.
pub(crate) fn changesets_bump_nothing<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
) -> Result<bool, GraphError> {
    let base_versions = ws.base_versions()?;
    let agg = aggregate(
        &ws.graph,
        &ws.identity,
        &ws.config,
        ws.git_access(),
        ws.tags()?,
        &base_versions,
        None,
        &crate::infer::NoInference,
    )?;
    Ok(agg.severities().is_empty())
}

pub fn plan_version_dated<R: CommandRunner, D: DependencyResolver, I: SeverityInference>(
    ws: &Workspace<'_, R, D>,
    inference: &I,
    opts: &VersionOptions,
    date: Option<&str>,
) -> Result<VersionPlan, GraphError> {
    let base_versions = ws.base_versions()?;
    let tags = ws.tags()?;
    let repository = ws.changelog_repository();

    let (pre_state, pre_json_original_text) = read_pre_state(ws)?;

    let agg = aggregate(
        &ws.graph,
        &ws.identity,
        &ws.config,
        ws.git_access(),
        tags,
        &base_versions,
        pre_state.as_ref(),
        inference,
    )?;

    // One git log per version plan when grouped changelogs have pending changesets; zero otherwise.
    let changeset_prs = if ws.config.changelog_layout == ChangelogLayout::Grouped && !agg.changelog_inputs.is_empty() {
        crate::changeset_prs::changeset_pull_requests(ws.git_access(), &ws.config.changesets_dir)?
    } else {
        BTreeMap::new()
    };

    let mut seed = agg.severities();
    let mut reasons = agg.reasons();
    // PreMode::Exit: seed a Patch for every pre-release package so `bump_target` finalizes it though the changesets were consumed.
    if let Some(ref pre) = pre_state
        && pre.mode == callisto_model::format::PreMode::Exit
    {
        for (id, ver) in &base_versions {
            if ver.is_prerelease() {
                seed.entry(id.clone()).or_insert(Severity::Patch);
                reasons
                    .entry(id.clone())
                    .or_insert(BumpReason::PreRelease { tag: pre.tag.clone() });
            }
        }
    }

    let input = CascadeInput {
        graph: &ws.graph,
        groups: &ws.config.groups,
        cfg: &ws.config.cascade,
        seed: &seed,
        reasons: &reasons,
        base: &base_versions,
        pre: pre_state.as_ref(),
        identity: &ws.identity,
    };

    let napi = crate::napi::NapiTargetsIndex::load(&ws.config.groups, &ws.root, &ws.graph)?;
    let group_check = crate::groups::pre_mutation_checks(&ws.config.groups, &base_versions, tags, &napi, &ws.root)?;

    let outcome = run_cascade(input)?;

    let mut bumps = Vec::new();
    let mut changelog_writes = Vec::new();

    // PERF-006: build a map once so each lookup inside the loop is O(1)
    // instead of O(N) (the previous packages().find() call).
    let pkg_map: HashMap<_, _> = ws.graph.packages().map(|p| (&p.id, p)).collect();

    for (id, &sev) in &outcome.severities {
        if sev == Severity::None {
            continue;
        }
        let pkg = pkg_map
            .get(id)
            .copied()
            .expect("every bumped package is in the workspace");
        let from = base_versions.get(id).cloned().ok_or_else(|| {
            GraphError::Manifest(callisto_model::ManifestError::MissingField {
                path: pkg.manifests.first().map(|m| m.path.clone()).unwrap_or_default(),
                field: "version",
            })
        })?;
        let to = outcome.targets.get(id).map(|t| t.version().clone()).ok_or_else(|| {
            GraphError::Manifest(callisto_model::ManifestError::MissingField {
                path: pkg.manifests.first().map(|m| m.path.clone()).unwrap_or_default(),
                field: "version",
            })
        })?;

        let mut writes = Vec::new();
        for decl in &pkg.manifests {
            if decl.role == callisto_model::ManifestRole::Canonical {
                writes.push(VersionWriteTarget::Manifest(decl.path.clone()));
            }
        }

        bumps.push(PlannedBump {
            package: id.clone(),
            from: from.clone(),
            to: to.clone(),
            severity: sev,
            governed_by: outcome.governed_by.get(id).cloned(),
            trigger: outcome.reasons.get(id).cloned(),
            writes,
        });

        if let Some(ch_path) = &pkg.changelog {
            let mut input = match agg.changelog_inputs.get(id).cloned() {
                Some(mut agg_input) => {
                    // Real changeset data: use it, but set the resolved target version.
                    agg_input.to = Some(to.clone());
                    if let Some(reason) = outcome.reasons.get(id)
                        && let Some(source) = map_reason_to_change_source(reason, id, &to, &outcome, &agg)
                    {
                        agg_input.entries.push(ChangelogEntry { severity: sev, source });
                    }
                    agg_input.entries.extend(dependency_update_entries(id, sev, &outcome));
                    agg_input
                }
                _ => {
                    // No changeset drove this bump (cascade, group, inference, pre-release).
                    // Synthesize a single entry describing the reason so that render_section()
                    // never receives an empty entries list (which returns EmptyInput).
                    let mut entries: Vec<ChangelogEntry> = outcome
                        .reasons
                        .get(id)
                        .and_then(|r| map_reason_to_change_source(r, id, &to, &outcome, &agg))
                        .map(|source| ChangelogEntry { severity: sev, source })
                        .into_iter()
                        .collect();
                    entries.extend(dependency_update_entries(id, sev, &outcome));
                    if entries.is_empty() {
                        let source = ChangeSource::Synthetic {
                            summary: format!(
                                "Version bump ({})",
                                match sev {
                                    Severity::Major => "major",
                                    Severity::Minor => "minor",
                                    Severity::Patch => "patch",
                                    Severity::None => "none",
                                }
                            ),
                        };
                        entries.push(ChangelogEntry { severity: sev, source });
                    }
                    ChangelogInput {
                        style: ChangelogStyle::default(),
                        package: id.clone(),
                        to: Some(to.clone()),
                        entries,
                    }
                }
            };

            input.style = changelog_style(ws, repository.as_ref(), tags, id, &from, &to, date, &changeset_prs);

            if let Some(group_name) = group_check
                .new_members
                .iter()
                .find(|(_, members)| members.contains(id))
                .map(|(name, _)| name.clone())
            {
                input.entries.push(ChangelogEntry {
                    severity: sev,
                    source: ChangeSource::NewGroupMember { group: group_name },
                });
            }

            changelog_writes.push(crate::plan::ChangelogWrite {
                changelog_path: ch_path.clone(),
                input,
            });
        }
    }

    let nothing_pending = agg.pending_changesets() == 0;

    // Reading the changesets comes first: an entry that names no package leaves its changeset on disk.
    let mut diagnostics = agg.diagnostics.clone();
    diagnostics.extend(outcome.diagnostics);
    diagnostics.extend(group_check.diagnostics);
    // A bump inferred from commits is a plan, so "no changesets" would contradict it.
    if nothing_pending
        && !agg.seeds.values().any(|seed| seed.is_fresh())
        && !opts.allow_empty_changesets
        && !ws.config.validation.allow_empty_changesets
    {
        diagnostics.push(callisto_model::Diagnostic {
            code: callisto_model::DiagnosticCode::EmptyChangeset,
            severity: callisto_model::DiagnosticSeverity::Warning,
            message: "No pending changesets found in workspace".to_string(),
            package: None,
            path: None,
            error_under_strict: true,
            governed_by: Some(callisto_model::ConfigKey::VALIDATION_ALLOW_EMPTY_CHANGESETS),
        });
    }

    escalate(&mut diagnostics, opts.strict);

    let (pre_state_update, delete_pre_json) = if let Some(mut state) = pre_state {
        if state.mode == callisto_model::format::PreMode::Exit {
            (None, Some(ws.config.pre_json_path()))
        } else {
            // Records ids aggregate() determined are newly-seen this run; see Aggregation::new_pre_changesets.
            if let Some(recorded) = state.changesets_mut() {
                for id in &agg.new_pre_changesets {
                    if !recorded.iter().any(|s| s == id) {
                        recorded.push(id.clone());
                    }
                }
            }
            (Some(state), None)
        }
    } else {
        (None, None)
    };

    let targets = bumps.iter().map(|b| (b.package.clone(), b.to.clone())).collect();
    let (platform_writes, optional_dep_updates) = platform_version_writes(ws, &targets)?;

    Ok(VersionPlan {
        bumps,
        rewrites: outcome.rewrites.into_values().collect(),
        platform_writes,
        optional_dep_updates,
        changelog_writes,
        consumed_changesets: agg.consumed,
        archived_changesets: agg.archived,
        inferred: agg.inference_commits.keys().cloned().collect(),
        pre_state_update,
        pre_json_path: ws.config.pre_json_path(),
        pre_json_original_text,
        delete_pre_json,
        diagnostics,
    })
}

/// Refuses a plan that releases an already tagged version, on any commit: `release` takes the tag as the release and
/// the consumed changesets would never ship. Answers from the tag index, so it starts no git process.
pub fn check_versions_untagged<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    plan: &VersionPlan,
) -> Result<(), GraphError> {
    let tags = ws.tags()?;
    let released: HashSet<_> = ws
        .graph
        .packages()
        .filter(|package| package.is_release_point())
        .map(|package| &package.id)
        .collect();
    let taken: Vec<String> = plan
        .bumps
        .iter()
        .filter(|bump| released.contains(&bump.package))
        .filter_map(|bump| {
            let tag = crate::commands::release_decision::tag_of_version(tags, &bump.package, &bump.to)?;
            Some(format!(
                "{} {} (tag `{tag}`)",
                bump.package.display_name(),
                bump.to.render()
            ))
        })
        .collect();
    if taken.is_empty() {
        Ok(())
    } else {
        Err(GraphError::VersionAlreadyTagged { taken })
    }
}

/// What differs between an interrupted run and this one, so a resume (or a dry run predicting one) must refuse (ADR 13).
///
/// `HEAD`, the tags, the Callisto version and the workspace must match, and `scratch`, the workspace loaded from the
/// checkpoint's worktree, must hold this workspace's tree in the checkpoint, so a plan made in another directory is
/// never applied here. It only reads, so it needs no permit.
pub fn resume_identity_changes<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    scratch: &Workspace<'_, R, D>,
    checkpoint: &callisto_model::vcs::Checkpoint,
    now: &callisto_model::vcs::CheckpointFacts,
) -> Result<Vec<String>, GraphError> {
    let then = &checkpoint.facts;
    let mut changes = Vec::new();
    if now.head != then.head {
        changes.push(format!("`HEAD` moved from {} to {}", then.head, now.head));
    }
    if now.tags != then.tags {
        changes.push("tags changed".to_string());
    }
    if now.workspace != then.workspace {
        changes.push(format!(
            "the checkpoint belongs to the workspace `{}`, not this one",
            then.workspace
        ));
    }
    if now.callisto_version != then.callisto_version {
        changes.push(format!(
            "Callisto changed from {} to {}",
            then.callisto_version, now.callisto_version
        ));
    }

    // Names can be lost on the way to the scratch checkout; the plan is this workspace's only when it was made from this
    // workspace's own tree in the checkpoint. Nothing else about another directory's plan is worth checking.
    let root = std::path::Path::new("");
    let rev = checkpoint.commit.as_str();
    if ws.git_access().blob_hash_at(rev, root)? != scratch.git_access().blob_hash_at(rev, root)? {
        changes.push(format!(
            "the plan was made in another directory of the checkpoint (`{}`), not this workspace",
            scratch.root.display()
        ));
    }
    Ok(changes)
}

/// The inputs of an interrupted run that changed in a way the run did not cause, so a resume must refuse (ADR 13).
///
/// `scratch` is the workspace loaded from the checkpoint's worktree and `plan` was made from it; its identity has
/// passed `resume_identity_changes`. The plan is applied there, without a lockfile refresh, so the worktree becomes the
/// tree a finished run leaves. Every file the plan was derived from (the manifests the loader opened, `callisto.toml`,
/// the changesets) and every file it writes must then be on disk either as the checkpoint recorded it or as that
/// expected tree has it, compared through Git's filters; a file the expected tree lacks counts as the run's deletion
/// only when the index lacks it too, so a changeset the user deleted by hand is a change. `permit` writes only into
/// `scratch`.
pub fn resume_input_changes<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    scratch: &Workspace<'_, R, D>,
    checkpoint: &callisto_model::vcs::Checkpoint,
    plan: &VersionPlan,
    runner: &R,
    permit: &callisto_model::ApplyPermit,
) -> Result<Vec<String>, GraphError> {
    let mut changes = Vec::new();
    let git = ws.git_access();
    let expected = scratch.git_access();
    let rev = checkpoint.commit.as_str();

    let apply_opts = crate::apply::ApplyOptions {
        refresh_lockfiles: false,
        transient: false,
    };
    crate::apply::apply_version_plan(&scratch.root, plan, runner, &apply_opts, permit)?;

    let mut inputs: BTreeSet<std::path::PathBuf> = ws.manifest_cache.borrow().keys().cloned().collect();
    inputs.insert(std::path::PathBuf::from(crate::config::resolve::CONFIG_FILE));
    // Discovery reads these to decide which directories are packages, and some of them without opening a manifest.
    inputs.extend(git.files_named(
        rev,
        &[
            crate::workspace_owner::PNPM_WORKSPACE_MANIFEST,
            callisto_model::ManifestFormat::PackageJson.file_name(),
            callisto_model::ManifestFormat::CargoToml.file_name(),
            callisto_model::ManifestFormat::PyprojectToml.file_name(),
        ],
    )?);
    inputs.extend(crate::apply::written_paths(plan));
    let dir = &ws.config.changesets_dir;
    inputs.extend(git.files_at(rev, dir)?);
    if let Ok(entries) = std::fs::read_dir(ws.root.join(dir)) {
        inputs.extend(
            entries
                .flatten()
                .filter(|entry| entry.path().is_file())
                .map(|entry| dir.join(entry.file_name())),
        );
    }
    let input_list: Vec<std::path::PathBuf> = inputs.into_iter().collect();
    let current_hashes = git.file_hashes(&input_list)?;
    let rev_specs: Vec<String> = input_list
        .iter()
        .map(|path| format!("{rev}:./{}", path.display()))
        .collect();
    let rev_hashes = git.object_ids(&rev_specs)?;
    let differed: Vec<std::path::PathBuf> = input_list
        .iter()
        .zip(rev_hashes)
        .filter_map(|(path, rev_hash)| {
            let current = current_hashes.get(path).and_then(Option::as_deref);
            (current != rev_hash.as_deref()).then(|| path.clone())
        })
        .collect();
    if differed.is_empty() {
        return Ok(changes);
    }
    let expected_hashes = expected.file_hashes(&differed)?;
    let missing_current: Vec<std::path::PathBuf> = differed
        .iter()
        .filter(|path| current_hashes.get(*path).and_then(Option::as_ref).is_none())
        .cloned()
        .collect();
    let staged_missing = git.staged_paths_in(&missing_current)?;
    for path in &differed {
        let current = current_hashes.get(path).and_then(Option::as_deref);
        let expected_hash = expected_hashes.get(path).and_then(Option::as_deref);
        // The run unstages a file before it deletes it, so a file that is gone but still staged was deleted by hand.
        let run_output = current == expected_hash && !(current.is_none() && staged_missing.contains(path));
        if !run_output {
            changes.push(format!("`{}` changed", path.display()));
        }
    }
    Ok(changes)
}

/// Refuses when a canonical manifest version differs from `HEAD` while release inputs remain or the change is staged.
pub fn check_partial_run<R: CommandRunner, D: DependencyResolver>(ws: &Workspace<'_, R, D>) -> Result<(), GraphError> {
    let Some(head) = ws.git_access().resolve_commit("HEAD")? else {
        return Ok(());
    };
    let head = head.as_str();

    // A pre-release cycle legitimately reruns `version` uncommitted; the staged-manifest check is scoped past it.
    let pre_mode = {
        let path = ws.root.join(ws.config.pre_json_path());
        let text = callisto_model::strict_fs::read_optional(&path).map_err(|e| GraphError::PreJsonRead {
            path: path.clone(),
            message: e.to_string(),
        })?;
        if let Some(text) = text {
            let state = callisto_model::format::parse_pre_json(&text).map_err(GraphError::PreJson)?;
            Some(state.mode)
        } else {
            None
        }
    };
    let in_pre_release_cycle = pre_mode == Some(callisto_model::format::PreMode::Pre);

    let changed = SourceChanges::since(ws, head)?;
    if changed.changed.is_empty() || in_pre_release_cycle {
        return Ok(());
    }
    let head_texts = RefCell::new(HashMap::new());
    let index_texts = RefCell::new(HashMap::new());
    prefetch_head_manifests(ws, head, &head_texts)?;
    prefetch_index_manifests(ws, &changed, &index_texts)?;

    // The paths that can set each manifest's version are found once and used by both passes below.
    let mut sources: HashMap<std::path::PathBuf, Vec<String>> = HashMap::new();
    let staged_manifests =
        canonical_manifest_staged_paths(ws, head, &changed, &head_texts, &index_texts, &mut sources)?;
    let pending = head_has_pending_changeset(ws, head)?
        || working_tree_has_pending_changeset(ws)?
        || !staged_manifests.is_empty();
    if !pending {
        return Ok(());
    }

    let mut head_reads = callisto_manifests::WorkspaceReads::default();
    let mut index_reads = callisto_manifests::WorkspaceReads::default();
    let base_versions = ws.base_versions()?;
    for pkg in ws.graph.packages() {
        let Some(disk) = base_versions.get(&pkg.id) else {
            continue;
        };
        for decl in pkg.canonical_manifests() {
            let path = super::release_decision::normalized_git_path(&decl.path)?;
            let Some(head_version) = manifest_version_at(ws, head, &path, &head_texts, &mut head_reads)? else {
                continue;
            };
            let index_path_changed =
                version_sources(ws, head, &changed, decl, &head_texts, &index_texts, &mut sources)?
                    .iter()
                    .any(|source| staged_manifests.contains(source));
            let index_version = if index_path_changed {
                manifest_version_in_index(ws, head, &path, &head_texts, &index_texts, &mut index_reads)?
            } else {
                None
            };
            let index_display = match &index_version {
                Some(version) => version.version.render().to_string(),
                None if index_path_changed => "absent".to_string(),
                None => head_version.version.render().to_string(),
            };
            let index_differs = index_path_changed
                && index_version
                    .as_ref()
                    .is_none_or(|version| version.version != head_version.version);
            let completing_prerelease = pre_mode == Some(callisto_model::format::PreMode::Exit)
                && disk.is_prerelease()
                && (!index_path_changed
                    || index_version
                        .as_ref()
                        .is_some_and(|version| version.version.is_prerelease()));
            if completing_prerelease {
                continue;
            }
            if *disk != head_version.version || index_differs {
                return Err(GraphError::PartialVersionRun {
                    path: head_version.authority,
                    disk: disk.clone(),
                    index: index_display,
                    head: head_version.version,
                });
            }
        }
    }

    Ok(())
}

/// Collects every canonical manifest path plus any Cargo workspace root candidates.
fn manifest_and_workspace_paths<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
) -> Result<BTreeSet<String>, GraphError> {
    let mut paths = BTreeSet::new();
    for decl in ws.graph.packages().flat_map(|pkg| pkg.canonical_manifests()) {
        for file in callisto_manifests::version_files(&ws.root, decl.ecosystem(), &decl.path)? {
            paths.insert(super::release_decision::normalized_git_path(&file)?);
        }
    }
    Ok(paths)
}

/// Fetches `paths` at `rev` (or the index when `rev` is empty) in one `git cat-file --batch`, populating `texts`.
/// A failed batch is non-fatal: callers fall back to per-path reads.
fn prefetch_blobs<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    rev: &str,
    paths: BTreeSet<String>,
    texts: &ManifestTexts,
) {
    if paths.is_empty() {
        return;
    }
    let objects: Vec<String> = paths
        .iter()
        .map(|path| super::release_decision::object_at(rev, path))
        .collect();
    let Ok(blobs) = batch_blobs(ws.git_access(), &objects) else {
        return;
    };
    let mut texts = texts.borrow_mut();
    for (path, blob) in paths.into_iter().zip(blobs) {
        texts.insert(
            path,
            match blob {
                BatchBlob::Blob(text) => Some(text),
                BatchBlob::Missing => None,
            },
        );
    }
}

/// Reads every canonical manifest and Cargo workspace candidate at `head` in one `git cat-file --batch`.
fn prefetch_head_manifests<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    texts: &ManifestTexts,
) -> Result<(), GraphError> {
    let paths = manifest_and_workspace_paths(ws)?;
    prefetch_blobs(ws, head, paths, texts);
    Ok(())
}

/// Reads index blobs needed by `version_source_paths` and `manifest_version_in_index` in one `git cat-file --batch`.
fn prefetch_index_manifests<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    changed: &SourceChanges,
    texts: &ManifestTexts,
) -> Result<(), GraphError> {
    let paths = if !changed.staged.is_empty() {
        manifest_and_workspace_paths(ws)?
    } else {
        let mut dirty_cargo = BTreeSet::new();
        for decl in ws.graph.packages().flat_map(|pkg| pkg.canonical_manifests()) {
            if decl.ecosystem() == callisto_model::Ecosystem::Cargo {
                let own = super::release_decision::normalized_git_path(&decl.path)?;
                if changed.changed.contains(&own) {
                    dirty_cargo.insert(own);
                }
            }
        }
        dirty_cargo
    };
    prefetch_blobs(ws, "", paths, texts);
    Ok(())
}

/// True when an untracked or tracked changeset remains in the configured directory on disk.
fn working_tree_has_pending_changeset<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
) -> Result<bool, GraphError> {
    // A Changesets v3 cycle keeps applied changesets in its archive until `pre exit` consumes them.
    for dir in [ws.config.changesets_dir.clone(), ws.config.pre_archive_dir()] {
        let files =
            crate::aggregate::list_changeset_files(&ws.root.join(&dir)).map_err(|error| GraphError::ApplyIo {
                path: dir.clone(),
                message: error.to_string(),
            })?;
        if !files.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// True when a canonical manifest differs between index and HEAD: `git add`ed by a prior `apply` but never committed.
fn canonical_manifest_staged_paths<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    changed: &SourceChanges,
    head_texts: &ManifestTexts,
    index_texts: &ManifestTexts,
    sources: &mut HashMap<std::path::PathBuf, Vec<String>>,
) -> Result<BTreeSet<String>, GraphError> {
    let mut paths = BTreeSet::new();
    for decl in ws.graph.packages().flat_map(|pkg| pkg.canonical_manifests()) {
        paths.extend(version_sources(
            ws,
            head,
            changed,
            decl,
            head_texts,
            index_texts,
            sources,
        )?);
    }
    // The index-versus-HEAD diff `SourceChanges` already read answers this for every path at once.
    Ok(paths.into_iter().filter(|path| changed.staged.contains(path)).collect())
}

/// True when `HEAD`'s tree still has an unconsumed changeset file, read from the commit, not the working tree.
fn head_has_pending_changeset<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
) -> Result<bool, GraphError> {
    Ok(head_dir_has_changeset(ws, head, &ws.config.changesets_dir)?
        || head_dir_has_changeset(ws, head, &ws.config.pre_archive_dir())?)
}

fn head_dir_has_changeset<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    dir: &std::path::Path,
) -> Result<bool, GraphError> {
    let dir = super::release_decision::normalized_git_path(dir)?;
    let names = ws.git_access().tree_entry_names(head, std::path::Path::new(&dir))?;
    Ok(names.iter().any(|name| name.ends_with(".md") && name != "README.md"))
}

fn manifest_blob_at<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    path: &str,
) -> Result<Option<String>, GraphError> {
    Ok(ws.git_access().read_at(head, std::path::Path::new(path))?)
}

fn manifest_blob_in_index<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    path: &str,
) -> Result<Option<String>, GraphError> {
    Ok(ws.git_access().read_index(std::path::Path::new(path))?)
}

/// The paths that differ from `HEAD` in the working tree or the index, and those that differ in the index alone.
struct SourceChanges {
    changed: BTreeSet<String>,
    staged: BTreeSet<String>,
}

impl SourceChanges {
    fn since<R: CommandRunner, D: DependencyResolver>(
        ws: &Workspace<'_, R, D>,
        head: &str,
    ) -> Result<Self, GraphError> {
        let git = ws.git_access();
        let mut changed: BTreeSet<String> = git
            .paths_differing_from(head, &[])?
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let staged: BTreeSet<String> = git
            .staged_paths_differing_from(head, &[])?
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        changed.extend(staged.iter().cloned());
        Ok(SourceChanges { changed, staged })
    }
}

/// [`version_source_paths`], remembered per manifest.
fn version_sources<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    changed: &SourceChanges,
    decl: &callisto_model::ManifestDecl,
    head_texts: &ManifestTexts,
    index_texts: &ManifestTexts,
    memo: &mut HashMap<std::path::PathBuf, Vec<String>>,
) -> Result<Vec<String>, GraphError> {
    if let Some(known) = memo.get(&decl.path) {
        return Ok(known.clone());
    }
    let sources = version_source_paths(ws, head, changed, decl, head_texts, index_texts)?;
    memo.insert(decl.path.clone(), sources.clone());
    Ok(sources)
}

/// Every path whose staged change could alter the effective version of `decl`: its own manifest and, for Cargo, each
/// manifest that could be the workspace root it inherits from. That includes the workspace the package names in the
/// working tree, and, when its own manifest has changed since `HEAD`, the one it named at `HEAD` and in the index.
fn version_source_paths<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    changed: &SourceChanges,
    decl: &callisto_model::ManifestDecl,
    head_texts: &ManifestTexts,
    index_texts: &ManifestTexts,
) -> Result<Vec<String>, GraphError> {
    let own = super::release_decision::normalized_git_path(&decl.path)?;
    let mut sources = Vec::new();
    for file in callisto_manifests::version_files(&ws.root, decl.ecosystem(), &decl.path)? {
        sources.push(super::release_decision::normalized_git_path(&file)?);
    }
    if decl.ecosystem() == callisto_model::Ecosystem::Cargo && changed.changed.contains(&own) {
        let own_path = std::path::Path::new(&own);
        let head_blob = cached_text(head_texts, own_path, |key| manifest_blob_at(ws, head, key))?;
        let index_blob = cached_text(index_texts, own_path, |key| manifest_blob_in_index(ws, key))?;
        for text in [head_blob, index_blob].into_iter().flatten() {
            if let Some(named) = callisto_manifests::named_workspace_manifest(&decl.path, &text)? {
                sources.push(super::release_decision::normalized_git_path(&named)?);
            }
        }
    }
    Ok(sources)
}

/// Manifest text by normalized path, fetched at most once per path.
type ManifestTexts = RefCell<HashMap<String, Option<String>>>;

fn cached_text(
    texts: &ManifestTexts,
    path: &std::path::Path,
    fetch: impl FnOnce(&str) -> Result<Option<String>, GraphError>,
) -> Result<Option<String>, GraphError> {
    let key = super::release_decision::normalized_git_path(path)?;
    if let Some(text) = texts.borrow().get(&key) {
        return Ok(text.clone());
    }
    let text = fetch(&key)?;
    texts.borrow_mut().insert(key, text.clone());
    Ok(text)
}

fn manifest_version_at<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    path: &str,
    texts: &ManifestTexts,
    reads: &mut callisto_manifests::WorkspaceReads,
) -> Result<Option<callisto_manifests::EffectiveManifestVersion>, GraphError> {
    let path = std::path::Path::new(path);
    let Ok(format) = callisto_model::ManifestFormat::from_path(path) else {
        return Ok(None);
    };
    let at_head = |other: &std::path::Path| cached_text(texts, other, |key| manifest_blob_at(ws, head, key));
    let Some(source) = at_head(path)? else {
        return Ok(None);
    };
    callisto_manifests::read_effective_version(format, &source, path, reads, at_head)
}

/// The version `path` has in the index; manifests it inherits from that the index lacks are read from `head`.
fn manifest_version_in_index<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    head: &str,
    path: &str,
    head_texts: &ManifestTexts,
    index_texts: &ManifestTexts,
    reads: &mut callisto_manifests::WorkspaceReads,
) -> Result<Option<callisto_manifests::EffectiveManifestVersion>, GraphError> {
    let manifest_path = std::path::Path::new(path);
    let Ok(format) = callisto_model::ManifestFormat::from_path(manifest_path) else {
        return Ok(None);
    };
    let Some(source) = cached_text(index_texts, manifest_path, |key| manifest_blob_in_index(ws, key))? else {
        return Ok(None);
    };
    let in_index_or_head =
        |other: &std::path::Path| match cached_text(index_texts, other, |key| manifest_blob_in_index(ws, key))? {
            Some(text) => Ok(Some(text)),
            None => cached_text(head_texts, other, |key| manifest_blob_at(ws, head, key)),
        };
    callisto_manifests::read_effective_version(format, &source, manifest_path, reads, in_index_or_head)
}

/// Platform manifest version writes and owner `optionalDependencies` pin updates
/// for every owner with a target version in `targets`. Sources: each owner's
/// attached platform manifests, plus `[[fixed-group]]`
/// platform members.
pub(crate) fn platform_version_writes<R: CommandRunner, D: DependencyResolver>(
    ws: &Workspace<'_, R, D>,
    targets: &std::collections::BTreeMap<callisto_model::PackageId, callisto_model::Version>,
) -> Result<(Vec<PlatformWrite>, Vec<crate::plan::OptionalDepUpdate>), GraphError> {
    let open_ctx = OpenContext::for_workspace_root(&ws.root)?;
    let pkg_map: HashMap<_, _> = ws.graph.packages().map(|p| (&p.id, p)).collect();

    let mut members: Vec<(&callisto_model::PackageId, &std::path::Path, &str)> = Vec::new();
    for pkg in ws.graph.packages() {
        members.extend(
            ws.identity
                .attached_platforms(pkg)
                .map(|(name, path)| (&pkg.id, path, name)),
        );
    }
    for group in ws.config.groups.fixed.values() {
        for member in group.members(GroupMemberKind::PlatformManifest) {
            if let GroupMember::PlatformManifest { owner, path, name, .. } = member {
                members.push((owner, path, name));
            }
        }
    }

    let mut seen = HashSet::new();
    let mut platform_writes = Vec::new();
    let mut optional_dep_map: std::collections::BTreeMap<std::path::PathBuf, Vec<(String, callisto_model::Version)>> =
        std::collections::BTreeMap::new();
    for (owner, path, name) in members {
        let Some(to) = targets.get(owner) else {
            continue;
        };
        if !seen.insert(path) {
            continue;
        }
        let fmt = callisto_model::ManifestFormat::from_path(path)?;
        let decl = callisto_model::ManifestDecl::new(path, ManifestRole::Canonical, fmt)?;
        let handle = open(&decl, &open_ctx)?;
        let current = handle.current_version()?;
        platform_writes.push(PlatformWrite {
            manifest: path.to_path_buf(),
            version: to.clone(),
            from: current,
        });

        // A dual-manifest owner declares its platforms in package.json, not Cargo.toml.
        for owner_decl in pkg_map.get(owner).into_iter().flat_map(|p| p.canonical_manifests()) {
            let owner_fmt = callisto_model::ManifestFormat::from_path(&owner_decl.path)?;
            let owner_manifest_decl =
                callisto_model::ManifestDecl::new(owner_decl.path.clone(), ManifestRole::Canonical, owner_fmt)?;
            // Cached: owner manifest is shared across every platform target under it.
            let owner_handle = crate::manifest_cache::open_cached(&ws.manifest_cache, &owner_manifest_decl, &open_ctx)?;
            if owner_handle
                .iter_dependencies()
                .any(|dep| dep.kind == callisto_model::DepKind::Optional && dep.name == name)
            {
                optional_dep_map
                    .entry(owner_decl.path.clone())
                    .or_default()
                    .push((name.to_string(), to.clone()));
                break;
            }
        }
    }
    let optional_dep_updates = optional_dep_map
        .into_iter()
        .map(|(manifest, updates)| crate::plan::OptionalDepUpdate { manifest, updates })
        .collect();
    Ok((platform_writes, optional_dep_updates))
}

#[cfg(test)]
mod tests;
