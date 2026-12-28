use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use callisto_manifests::{open, CargoToml, Manifest, OpenContext, PackageJson, PyprojectToml, WorkspaceCargoResolver};
use callisto_model::vcs::GitAccess;
use callisto_model::{
    ApplyPermit, CommandError, CommandRunner, DepKind, Ecosystem, LockfileRefreshResult, ManifestFormat, ManifestRole,
    Version,
};

use crate::cascade::DepWriteTarget;
use crate::cascade::SpecRewrite;
use crate::commands::registry_argv::NpmPackageManager;
use crate::error::GraphError;
use crate::plan::{OptionalDepUpdate, PlannedBump, PlatformWrite, VersionPlan, VersionWriteTarget};
use crate::workspace_owner::{npm_workspace_dir, python_workspace_dir, NPM_LOCKFILES, PYPI_LOCKFILES};

/// Options governing how a version plan is applied to the workspace.
#[derive(Clone, Debug, Default)]
pub struct ApplyOptions {
    /// When true, regenerate each affected ecosystem's lockfile after applying, in transient mode too.
    pub refresh_lockfiles: bool,
    /// When true (snapshot mode), manifest mutations are written to disk
    /// but changelog prepends (step 7), changeset deletions (step 8), and
    /// git staging (step 11) are suppressed.
    pub transient: bool,
}

/// The result of a successful [`apply_version_plan`] call, describing which paths were written and staged.
#[derive(Clone, Debug, Default)]
pub struct ApplyOutcome {
    /// One entry per lockfile refreshed by this apply; `None` when refresh was skipped or nothing ran.
    pub lockfile_refresh_results: Option<Vec<LockfileRefreshResult>>,
    /// Paths written and staged via `git add`, relative to the workspace root.
    pub staged: Vec<PathBuf>,
}

#[derive(Debug, Default)]
pub(crate) struct ManifestWriteGroup {
    pub(crate) bump: Option<(usize, callisto_model::Version)>,
    pub(crate) rewrite_indices: Vec<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct ManifestWriteClassification {
    pub(crate) batched: BTreeMap<PathBuf, ManifestWriteGroup>,
    /// Root-manifest paths written exclusively through
    /// `WorkspaceCargoResolver` (`CargoWorkspacePackage`/
    /// `CargoWorkspaceDependency` targets), with no competing write to the
    /// same physical file through the `Manifest` trait's `open()` path.
    /// Consumed the same way as `batched`, but via `WorkspaceCargoResolver`
    /// instead of `open()` -- see `apply_version_plan`'s resolver-batched
    /// loop.
    pub(crate) resolver_batched: BTreeMap<PathBuf, ManifestWriteGroup>,
    /// Paths that receive writes through BOTH the `Manifest` trait and
    /// `WorkspaceCargoResolver` -- the mixed-routing data-loss/ordering
    /// hazard.
    /// Never batched on either side; each write is applied individually,
    /// strictly in plan order, exactly as before this change.
    pub(crate) excluded: BTreeSet<PathBuf>,
}

pub(crate) fn classify_manifest_writes(plan: &VersionPlan) -> ManifestWriteClassification {
    let mut resolver_by_path: BTreeMap<PathBuf, ManifestWriteGroup> = BTreeMap::new();
    for (idx, bump) in plan.bumps.iter().enumerate() {
        for write in &bump.writes {
            if let VersionWriteTarget::CargoWorkspacePackage { root_manifest } = write {
                resolver_by_path.entry(root_manifest.clone()).or_default().bump = Some((idx, bump.to.clone()));
            }
        }
    }
    for (idx, rewrite) in plan.rewrites.iter().enumerate() {
        if let DepWriteTarget::CargoWorkspaceDependency { root_manifest } = &rewrite.key.target {
            resolver_by_path
                .entry(root_manifest.clone())
                .or_default()
                .rewrite_indices
                .push(idx);
        }
    }

    let mut by_path: BTreeMap<PathBuf, ManifestWriteGroup> = BTreeMap::new();
    for (idx, bump) in plan.bumps.iter().enumerate() {
        for write in &bump.writes {
            if let VersionWriteTarget::Manifest(p) = write {
                by_path.entry(p.clone()).or_default().bump = Some((idx, bump.to.clone()));
            }
        }
    }
    for (idx, rewrite) in plan.rewrites.iter().enumerate() {
        if let DepWriteTarget::Manifest(p) = &rewrite.key.target {
            by_path.entry(p.clone()).or_default().rewrite_indices.push(idx);
        }
    }

    let mut batched = BTreeMap::new();
    let mut excluded = BTreeSet::new();
    for (path, group) in by_path {
        if resolver_by_path.contains_key(&path) {
            excluded.insert(path);
        } else {
            batched.insert(path, group);
        }
    }

    // Paths not mixed-routed are written only through WorkspaceCargoResolver, so they batch into one load/mutate/persist cycle.
    let resolver_batched: BTreeMap<PathBuf, ManifestWriteGroup> = resolver_by_path
        .into_iter()
        .filter(|(path, _)| !excluded.contains(path))
        .collect();

    ManifestWriteClassification {
        batched,
        resolver_batched,
        excluded,
    }
}

/// Whether `root/path` exists; a failure to look is an error, never "deleted".
fn path_exists(root: &Path, path: &Path) -> Result<bool, GraphError> {
    callisto_model::strict_fs::exists(&root.join(path)).map_err(|e| GraphError::ApplyIo {
        path: path.to_path_buf(),
        message: e.to_string(),
    })
}

/// The original and proposed contents of one workspace-relative file edited by a [`VersionPlan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFileDiff {
    pub path: PathBuf,
    pub original: String,
    pub proposed: String,
}

/// Computes the exact file edits `plan` would perform on `root`, purely in memory with zero disk writes.
///
/// Covers manifests (including mixed workspace-root `Cargo.toml` and platform/optional-dependency updates),
/// changelogs, `pre.json` updates or deletion, consumed changesets, and archived changesets. Skips lockfiles,
/// omits unchanged files, and returns diffs sorted by workspace-relative path.
pub fn preview_version_plan(root: &Path, plan: &VersionPlan) -> Result<Vec<PlannedFileDiff>, GraphError> {
    let mut originals: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut overlay: BTreeMap<PathBuf, String> = BTreeMap::new();

    let ctx = OpenContext::for_workspace_root(root)?;
    let classification = classify_manifest_writes(plan);

    for step in write_steps(plan, &classification) {
        preview_write_step(&step, plan, root, &ctx, &mut originals, &mut overlay)?;
    }

    for cl in &plan.changelog_writes {
        let rendered = crate::changelog::render_section(&cl.input)?;
        let current = if let Some(text) = overlay.get(&cl.changelog_path) {
            Some(text.clone())
        } else {
            let disk = callisto_model::strict_fs::read_optional(&root.join(&cl.changelog_path)).map_err(|e| {
                crate::changelog::ChangelogError::ReadFailed {
                    path: cl.changelog_path.clone(),
                    message: e.to_string(),
                }
            })?;
            originals
                .entry(cl.changelog_path.clone())
                .or_insert_with(|| disk.clone().unwrap_or_default());
            disk
        };
        if let Some(updated) =
            crate::changelog::prepend_text(current.as_deref(), &cl.input.package.display_name(), &rendered)
        {
            overlay.insert(cl.changelog_path.clone(), updated);
        }
    }

    for cs_path in &plan.consumed_changesets {
        preview_delete(root, cs_path, &mut originals, &mut overlay)?;
    }

    for archived in &plan.archived_changesets {
        preview_delete(root, &archived.from, &mut originals, &mut overlay)?;
        if !archived.duplicate {
            if !originals.contains_key(&archived.to) {
                let existing = callisto_model::strict_fs::read_optional(&root.join(&archived.to))
                    .map_err(|e| GraphError::ApplyIo {
                        path: archived.to.clone(),
                        message: e.to_string(),
                    })?
                    .unwrap_or_default();
                originals.insert(archived.to.clone(), existing);
            }
            overlay.insert(archived.to.clone(), archived.text.clone());
        }
    }

    if let Some(ref pre_state) = plan.pre_state_update {
        let rel_pre_path = plan.pre_json_path.clone();
        let original = match &plan.pre_json_original_text {
            Some(existing) => existing.clone(),
            None => callisto_model::strict_fs::read_optional(&root.join(&rel_pre_path))
                .map_err(|e| GraphError::ApplyIo {
                    path: rel_pre_path.clone(),
                    message: e.to_string(),
                })?
                .unwrap_or_default(),
        };
        let proposed = match &plan.pre_json_original_text {
            Some(existing) => callisto_model::format::write_pre_json_preserving(pre_state, existing),
            None => callisto_model::format::write_pre_json(pre_state),
        };
        originals.entry(rel_pre_path.clone()).or_insert(original);
        overlay.insert(rel_pre_path, proposed);
    } else if let Some(rel_pre_path) = &plan.delete_pre_json {
        preview_delete(root, rel_pre_path, &mut originals, &mut overlay)?;
    }

    let diffs = overlay
        .into_iter()
        .filter_map(|(path, proposed)| {
            let original = originals.remove(&path).unwrap_or_default();
            (original != proposed).then_some(PlannedFileDiff {
                path,
                original,
                proposed,
            })
        })
        .collect();
    Ok(diffs)
}

fn preview_delete(
    root: &Path,
    path: &Path,
    originals: &mut BTreeMap<PathBuf, String>,
    overlay: &mut BTreeMap<PathBuf, String>,
) -> Result<(), GraphError> {
    if let Some(existing) =
        callisto_model::strict_fs::read_optional(&root.join(path)).map_err(|e| GraphError::ApplyIo {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?
    {
        originals.entry(path.to_path_buf()).or_insert(existing);
        overlay.insert(path.to_path_buf(), String::new());
    }
    Ok(())
}

/// Returns the latest in-memory text of `path`, reading from disk once and recording it in `originals` if absent.
fn manifest_text_for_preview(
    root: &Path,
    path: &Path,
    originals: &mut BTreeMap<PathBuf, String>,
    overlay: &BTreeMap<PathBuf, String>,
) -> Result<String, GraphError> {
    if let Some(text) = overlay.get(path) {
        return Ok(text.clone());
    }
    let content = fs::read_to_string(root.join(path)).map_err(|e| callisto_model::ManifestError::Read {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    originals.entry(path.to_path_buf()).or_insert_with(|| content.clone());
    Ok(content)
}

fn open_canonical_from_source(
    path: &Path,
    content: &str,
    ctx: &OpenContext<'_>,
) -> Result<Box<dyn Manifest>, GraphError> {
    let fmt = callisto_model::ManifestFormat::from_path(path)?;
    let decl = callisto_model::ManifestDecl::new(path, ManifestRole::Canonical, fmt)?;
    let manifest: Box<dyn Manifest> = match fmt {
        ManifestFormat::CargoToml => Box::new(CargoToml::from_source(&decl, content, ctx)?),
        ManifestFormat::PackageJson => Box::new(PackageJson::from_source(&decl, content, ctx)?),
        ManifestFormat::PyprojectToml => Box::new(PyprojectToml::from_source(&decl, content, ctx)?),
        other => {
            return Err(callisto_model::ManifestError::ReadOnlyFormat {
                path: path.to_path_buf(),
                format: other,
                reason: "not implemented yet",
            }
            .into());
        }
    };
    Ok(manifest)
}

fn preview_write_step(
    step: &WriteStep<'_>,
    plan: &VersionPlan,
    root: &Path,
    ctx: &OpenContext<'_>,
    originals: &mut BTreeMap<PathBuf, String>,
    overlay: &mut BTreeMap<PathBuf, String>,
) -> Result<(), GraphError> {
    match step {
        WriteStep::Manifest { path, group } => {
            let content = manifest_text_for_preview(root, path, originals, overlay)?;
            let mut handle = open_canonical_from_source(path, &content, ctx)?;
            let mut mutated = false;
            if let Some((bump_idx, target_version)) = &group.bump {
                let bump = &plan.bumps[*bump_idx];
                mutated = write_version_guarded(handle.as_mut(), path, &bump.from, target_version)?;
            }
            for rewrite_idx in &group.rewrite_indices {
                rewrite_dependency(handle.as_mut(), &plan.rewrites[*rewrite_idx])?;
                mutated = true;
            }
            if mutated {
                overlay.insert((*path).clone(), handle.render()?);
            }
        }
        WriteStep::WorkspaceRoot { root_manifest, group } => {
            let content = manifest_text_for_preview(root, root_manifest, originals, overlay)?;
            let mut ws_res = WorkspaceCargoResolver::from_source(root, root_manifest, &content)?;
            let mut mutated = false;
            if let Some((_, target_version)) = &group.bump {
                ws_res.write_version(target_version)?;
                mutated = true;
            }
            for rewrite_idx in &group.rewrite_indices {
                let rewrite = &plan.rewrites[*rewrite_idx];
                ws_res.write_dependency(&rewrite.key.name, rewrite.to.clone())?;
                mutated = true;
            }
            if mutated {
                overlay.insert((*root_manifest).clone(), ws_res.render());
            }
        }
        WriteStep::MixedManifestVersion { path, bump } => {
            let content = manifest_text_for_preview(root, path, originals, overlay)?;
            let mut handle = open_canonical_from_source(path, &content, ctx)?;
            if write_version_guarded(handle.as_mut(), path, &bump.from, &bump.to)? {
                overlay.insert((*path).clone(), handle.render()?);
            }
        }
        WriteStep::MixedWorkspaceVersion { root_manifest, to } => {
            let content = manifest_text_for_preview(root, root_manifest, originals, overlay)?;
            let mut ws_res = WorkspaceCargoResolver::from_source(root, root_manifest, &content)?;
            ws_res.write_version(to)?;
            overlay.insert((*root_manifest).clone(), ws_res.render());
        }
        WriteStep::MixedManifestRewrite { path, rewrite } => {
            let content = manifest_text_for_preview(root, path, originals, overlay)?;
            let mut handle = open_canonical_from_source(path, &content, ctx)?;
            rewrite_dependency(handle.as_mut(), rewrite)?;
            overlay.insert((*path).clone(), handle.render()?);
        }
        WriteStep::MixedWorkspaceRewrite { root_manifest, rewrite } => {
            let content = manifest_text_for_preview(root, root_manifest, originals, overlay)?;
            let mut ws_res = WorkspaceCargoResolver::from_source(root, root_manifest, &content)?;
            ws_res.write_dependency(&rewrite.key.name, rewrite.to.clone())?;
            overlay.insert((*root_manifest).clone(), ws_res.render());
        }
        WriteStep::PlatformVersion(write) => {
            let content = manifest_text_for_preview(root, &write.manifest, originals, overlay)?;
            let mut handle = open_canonical_from_source(&write.manifest, &content, ctx)?;
            if write_version_guarded(handle.as_mut(), &write.manifest, &write.from, &write.version)? {
                overlay.insert(write.manifest.clone(), handle.render()?);
            }
        }
        WriteStep::OptionalDependencies(update) => {
            let content = manifest_text_for_preview(root, &update.manifest, originals, overlay)?;
            let mut handle = open_canonical_from_source(&update.manifest, &content, ctx)?;
            handle.update_optional_dependencies(&update.updates)?;
            overlay.insert(update.manifest.clone(), handle.render()?);
        }
    }
    Ok(())
}

/// Proof that [`validate_plan`] passed, carrying the resolved Cargo workspaces and lockfile directories so
/// [`apply_validated_plan`] skips a second preflight pass.
pub struct ValidatedApply {
    cargo_workspaces: BTreeSet<PathBuf>,
    lockfile_dirs: LockfileDirs,
}

/// Writes `plan` to disk and stages the touched paths in git.
///
/// Every side effect here is unconditional -- whether to apply at all is
/// the caller's decision, which is why an [`ApplyPermit`] is required
/// rather than a `dry_run` bool: a bool carries no guarantee any caller
/// actually consulted it. A dry-run caller can't obtain a permit and
/// simply doesn't call this function; it reports `plan` instead.
///
/// # Errors
///
/// - A target the plan would write that cannot be written (missing, a directory, behind a symbolic link, unreadable
///   or in a directory that takes no new file); this is checked for every target before the first write.
/// - Manifest parse/write failures (malformed TOML/JSON, unsupported format).
/// - Git subprocess failures (`git add`/`git rm --cached` non-zero exit).
/// - I/O errors writing changelog sections or `pre.json`.
pub fn apply_version_plan<R: CommandRunner>(
    root: &Path,
    plan: &VersionPlan,
    runner: &R,
    opts: &ApplyOptions,
    permit: &ApplyPermit,
) -> Result<ApplyOutcome, GraphError> {
    let validated = validate_plan(root, plan, opts, permit, runner)?;
    apply_validated_plan(root, plan, runner, opts, permit, validated)
}

/// Applies `plan` using the proof and workspace resolution already produced by [`validate_plan`].
pub fn apply_validated_plan<R: CommandRunner>(
    root: &Path,
    plan: &VersionPlan,
    runner: &R,
    opts: &ApplyOptions,
    permit: &ApplyPermit,
    validated: ValidatedApply,
) -> Result<ApplyOutcome, GraphError> {
    let mut outcome = ApplyOutcome::default();
    let mut modified_paths = Vec::new();
    let mut deferred_deletions = Vec::new();

    let ctx = OpenContext::for_workspace_root(root)?;
    let ValidatedApply {
        cargo_workspaces,
        lockfile_dirs,
    } = validated;
    let pypi_refreshes = if opts.refresh_lockfiles {
        pypi_lockfile_refreshes(runner, root, &lockfile_dirs)?
    } else {
        Vec::new()
    };
    let classification = classify_manifest_writes(plan);

    for step in write_steps(plan, &classification) {
        modified_paths.push(apply_write_step(&step, plan, root, &ctx, permit)?);
    }

    if !opts.transient {
        for cl in &plan.changelog_writes {
            let rendered = crate::changelog::render_section(&cl.input)?;
            crate::changelog::prepend(
                root,
                &cl.changelog_path,
                &cl.input.package.display_name(),
                &rendered,
                permit,
            )?;
            modified_paths.push(cl.changelog_path.clone());
        }

        for cs_path in &plan.consumed_changesets {
            deferred_deletions.push(cs_path.clone());
        }
        for archived in &plan.archived_changesets {
            if archived.duplicate {
                crate::note::note_once(format!(
                    "note: removing `{}`: it duplicates `{}`, which this pre cycle already released",
                    archived.from.display(),
                    archived.to.display()
                ));
                deferred_deletions.push(archived.from.clone());
                continue;
            }
            let from = root.join(&archived.from);
            let to = root.join(&archived.to);
            if !path_exists(root, &archived.from)? {
                // A resumed run finds the move done when the archive holds exactly the planned note.
                let archived_text = fs::read_to_string(&to).ok();
                if archived_text.as_deref() != Some(archived.text.as_str()) {
                    return Err(GraphError::ApplyIo {
                        path: archived.from.clone(),
                        message: format!(
                            "{} is missing and `{}` does not hold the note it would be archived as",
                            from.display(),
                            archived.to.display()
                        ),
                    });
                }
                modified_paths.push(archived.to.clone());
                deferred_deletions.push(archived.from.clone());
                continue;
            }
            callisto_model::atomic::atomic_write(&to, &archived.text, permit).map_err(|e| GraphError::ApplyIo {
                path: archived.to.clone(),
                message: e.to_string(),
            })?;
            modified_paths.push(archived.to.clone());
            deferred_deletions.push(archived.from.clone());
        }

        if let Some(ref pre_state) = plan.pre_state_update {
            // Written from `plan.pre_json_path`, not derived from `consumed_changesets` (always empty in pre mode).
            let rel_pre_path = plan.pre_json_path.clone();
            let pre_path = root.join(&rel_pre_path);
            let text = match &plan.pre_json_original_text {
                Some(existing) => callisto_model::format::write_pre_json_preserving(pre_state, existing),
                None => callisto_model::format::write_pre_json(pre_state),
            };
            callisto_model::atomic::atomic_write(&pre_path, &text, permit).map_err(|e| GraphError::ApplyIo {
                path: rel_pre_path.clone(),
                message: e.to_string(),
            })?;
            modified_paths.push(rel_pre_path);
        } else if let Some(rel_pre_path) = &plan.delete_pre_json {
            deferred_deletions.push(rel_pre_path.clone());
        }
    }

    // Must run before the staging loop below, so refreshed lockfiles are on disk to be staged.
    if opts.refresh_lockfiles {
        let refresh_results = refresh_lockfiles(runner, root, &cargo_workspaces, &pypi_refreshes, &lockfile_dirs)?;
        if !refresh_results.is_empty() {
            outcome.lockfile_refresh_results = Some(refresh_results);
        }
    }

    // Stage each lockfile of an active ecosystem that exists beside the workspace the plan wrote into.
    let mut lockfile_paths: Vec<PathBuf> = Vec::new();
    for p in lockfile_candidate_paths(&lockfile_dirs, &cargo_workspaces) {
        if path_exists(root, &p)? && !modified_paths.contains(&p) {
            lockfile_paths.push(p.clone());
            modified_paths.push(p);
        }
    }

    // A lockfile that a .gitignore ignores (a library's `Cargo.lock`, say) is not meant to be committed: refreshed on disk,
    // never staged. Anything else the plan stages was checked before the first write.
    if !opts.transient {
        let ignored = preflight::ignored_paths(runner, root, &lockfile_paths)?;
        modified_paths.retain(|path| !ignored.contains(path));
    }

    if !opts.transient && (!modified_paths.is_empty() || !deferred_deletions.is_empty()) {
        // Stage all written release state before consuming its inputs. If a refresh or add fails,
        // the changesets/pre-state remain available; if removal staging fails, the manifest diff
        // still identifies the interrupted run.
        let mut existing = Vec::new();
        let mut deleted = Vec::new();
        for path in &modified_paths {
            if path_exists(root, path)? {
                existing.push(path);
            } else {
                deleted.push(path);
            }
        }

        let git = GitAccess::new(root, runner);
        if !existing.is_empty() {
            git.stage_paths(&existing, permit)?;
        }

        if !deleted.is_empty() {
            git.unstage_removed_paths(&deleted, permit)?;
        }

        if !deferred_deletions.is_empty() {
            let deferred: Vec<&PathBuf> = deferred_deletions.iter().collect();
            git.unstage_removed_paths(&deferred, permit)?;

            // Keep the inputs on disk until their removal is staged so a failed index update can be retried.
            for path in &deferred_deletions {
                match fs::remove_file(root.join(path)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        return Err(GraphError::ApplyIo {
                            path: path.clone(),
                            message: e.to_string(),
                        })
                    }
                }
            }
            modified_paths.extend(deferred_deletions.iter().cloned());
        }

        outcome.staged = modified_paths;
    }

    Ok(outcome)
}

/// Everything `apply_version_plan` checks before its first write: that each target can be written and staged, and that
/// the Cargo workspaces and lockfile directories it will refresh resolve. A caller that must not leave state behind
/// when the apply cannot start (a checkpoint) runs this first.
pub fn validate_plan<R: CommandRunner>(
    root: &Path,
    plan: &VersionPlan,
    opts: &ApplyOptions,
    permit: &ApplyPermit,
    runner: &R,
) -> Result<ValidatedApply, GraphError> {
    preflight::check(root, plan, opts, permit, runner)?;
    let active = active_ecosystems(plan);
    let cargo_workspaces = if active.contains(&Ecosystem::Cargo) {
        touched_cargo_workspaces(root, plan)?
    } else {
        BTreeSet::new()
    };
    let lockfile_dirs = lockfile_dirs(root, plan, &active)?;
    Ok(ValidatedApply {
        cargo_workspaces,
        lockfile_dirs,
    })
}

fn lockfile_candidate_paths(dirs: &LockfileDirs, cargo_workspaces: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
    let beside = |dirs: &BTreeSet<PathBuf>, names: &[&str]| -> Vec<PathBuf> {
        dirs.iter()
            .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
            .collect()
    };
    beside(&dirs.npm, &NPM_LOCKFILES)
        .into_iter()
        .chain(beside(&dirs.pypi, &PYPI_LOCKFILES))
        .chain(cargo_workspaces.iter().map(|workspace| cargo_lockfile(workspace)))
        .collect()
}

/// Every path `plan` writes, creates or deletes (manifests, changelogs, consumed changesets, `pre.json`). Lockfiles
/// are not included: tools refresh them.
pub fn written_paths(plan: &VersionPlan) -> BTreeSet<PathBuf> {
    preflight::written_paths(plan)
}

/// One physical write of a version plan, in the order it must happen.
enum WriteStep<'p> {
    /// One load/mutate/persist cycle over a manifest only the `Manifest` trait writes: the
    /// version bump (idempotency-guarded) first, then every dependency rewrite, one persist.
    Manifest {
        path: &'p PathBuf,
        group: &'p ManifestWriteGroup,
    },
    /// The same cycle for a Cargo workspace root only the `WorkspaceCargoResolver` writes. Its
    /// writes carry no idempotency precondition.
    WorkspaceRoot {
        root_manifest: &'p PathBuf,
        group: &'p ManifestWriteGroup,
    },
    /// Mixed-routing manifests (written through both routes) are never batched: each write is
    /// its own load/persist, strictly in plan order.
    MixedManifestVersion {
        path: &'p PathBuf,
        bump: &'p PlannedBump,
    },
    MixedWorkspaceVersion {
        root_manifest: &'p PathBuf,
        to: &'p Version,
    },
    MixedManifestRewrite {
        path: &'p PathBuf,
        rewrite: &'p SpecRewrite,
    },
    MixedWorkspaceRewrite {
        root_manifest: &'p PathBuf,
        rewrite: &'p SpecRewrite,
    },
    PlatformVersion(&'p PlatformWrite),
    OptionalDependencies(&'p OptionalDepUpdate),
}

/// Orders every manifest write once, so execution is a single `match` and the per-file order
/// (bump, then rewrites, then one persist) is data rather than control flow.
fn write_steps<'p>(plan: &'p VersionPlan, classification: &'p ManifestWriteClassification) -> Vec<WriteStep<'p>> {
    let mut steps = Vec::new();
    for (path, group) in &classification.batched {
        steps.push(WriteStep::Manifest { path, group });
    }
    for (root_manifest, group) in &classification.resolver_batched {
        steps.push(WriteStep::WorkspaceRoot { root_manifest, group });
    }
    for bump in &plan.bumps {
        for write in &bump.writes {
            match write {
                VersionWriteTarget::Manifest(path) if classification.excluded.contains(path) => {
                    steps.push(WriteStep::MixedManifestVersion { path, bump });
                }
                VersionWriteTarget::CargoWorkspacePackage { root_manifest }
                    if !classification.resolver_batched.contains_key(root_manifest) =>
                {
                    steps.push(WriteStep::MixedWorkspaceVersion {
                        root_manifest,
                        to: &bump.to,
                    });
                }
                _ => {}
            }
        }
    }
    for rewrite in &plan.rewrites {
        match &rewrite.key.target {
            DepWriteTarget::Manifest(path) if classification.excluded.contains(path) => {
                steps.push(WriteStep::MixedManifestRewrite { path, rewrite });
            }
            DepWriteTarget::CargoWorkspaceDependency { root_manifest }
                if !classification.resolver_batched.contains_key(root_manifest) =>
            {
                steps.push(WriteStep::MixedWorkspaceRewrite { root_manifest, rewrite });
            }
            _ => {}
        }
    }
    steps.extend(plan.platform_writes.iter().map(WriteStep::PlatformVersion));
    steps.extend(plan.optional_dep_updates.iter().map(WriteStep::OptionalDependencies));
    steps
}

/// Performs one step and returns the path to stage.
fn apply_write_step(
    step: &WriteStep<'_>,
    plan: &VersionPlan,
    root: &Path,
    ctx: &OpenContext<'_>,
    permit: &ApplyPermit,
) -> Result<PathBuf, GraphError> {
    match step {
        WriteStep::Manifest { path, group } => {
            let mut handle = open_canonical(path, ctx)?;
            let mut mutated = false;
            if let Some((bump_idx, target_version)) = &group.bump {
                let bump = &plan.bumps[*bump_idx];
                mutated = write_version_guarded(handle.as_mut(), path, &bump.from, target_version)?;
            }
            for rewrite_idx in &group.rewrite_indices {
                rewrite_dependency(handle.as_mut(), &plan.rewrites[*rewrite_idx])?;
                mutated = true;
            }
            if mutated {
                handle.persist(permit)?;
            }
            Ok((*path).clone())
        }
        WriteStep::WorkspaceRoot { root_manifest, group } => {
            let mut ws_res = WorkspaceCargoResolver::load_at(root, root_manifest)?;
            let mut mutated = false;
            if let Some((_, target_version)) = &group.bump {
                ws_res.write_version(target_version)?;
                mutated = true;
            }
            for rewrite_idx in &group.rewrite_indices {
                let rewrite = &plan.rewrites[*rewrite_idx];
                ws_res.write_dependency(&rewrite.key.name, rewrite.to.clone())?;
                mutated = true;
            }
            if mutated {
                ws_res.persist(permit)?;
            }
            Ok((*root_manifest).clone())
        }
        WriteStep::MixedManifestVersion { path, bump } => {
            let mut handle = open_canonical(path, ctx)?;
            if write_version_guarded(handle.as_mut(), path, &bump.from, &bump.to)? {
                handle.persist(permit)?;
            }
            Ok((*path).clone())
        }
        WriteStep::MixedWorkspaceVersion { root_manifest, to } => {
            let mut ws_res = WorkspaceCargoResolver::load_at(root, root_manifest)?;
            ws_res.write_version(to)?;
            ws_res.persist(permit)?;
            Ok((*root_manifest).clone())
        }
        WriteStep::MixedManifestRewrite { path, rewrite } => {
            let mut handle = open_canonical(path, ctx)?;
            rewrite_dependency(handle.as_mut(), rewrite)?;
            handle.persist(permit)?;
            Ok((*path).clone())
        }
        WriteStep::MixedWorkspaceRewrite { root_manifest, rewrite } => {
            let mut ws_res = WorkspaceCargoResolver::load_at(root, root_manifest)?;
            ws_res.write_dependency(&rewrite.key.name, rewrite.to.clone())?;
            ws_res.persist(permit)?;
            Ok((*root_manifest).clone())
        }
        WriteStep::PlatformVersion(write) => {
            let mut handle = open_canonical(&write.manifest, ctx)?;
            if write_version_guarded(handle.as_mut(), &write.manifest, &write.from, &write.version)? {
                handle.persist(permit)?;
            }
            Ok(write.manifest.clone())
        }
        WriteStep::OptionalDependencies(update) => {
            let mut handle = open_canonical(&update.manifest, ctx)?;
            handle.update_optional_dependencies(&update.updates)?;
            handle.persist(permit)?;
            Ok(update.manifest.clone())
        }
    }
}

fn open_canonical(path: &Path, ctx: &OpenContext<'_>) -> Result<Box<dyn Manifest>, GraphError> {
    let fmt = callisto_model::ManifestFormat::from_path(path)?;
    let decl = callisto_model::ManifestDecl::new(path, ManifestRole::Canonical, fmt)?;
    Ok(open(&decl, ctx)?)
}

/// Writes `to` unless the manifest already has it, and refuses any version other than `from`:
/// the precondition that makes re-running an interrupted apply safe. Returns whether it wrote.
fn write_version_guarded(
    handle: &mut dyn Manifest,
    path: &Path,
    from: &Version,
    to: &Version,
) -> Result<bool, GraphError> {
    let current = handle.current_version()?;
    if current == *to {
        return Ok(false);
    }
    if current != *from {
        return Err(GraphError::UnexpectedManifestVersion {
            path: path.to_path_buf(),
            expected_from: from.clone(),
            expected_to: to.clone(),
            found: current,
        });
    }
    handle.write_version(to)?;
    Ok(true)
}

fn rewrite_dependency(handle: &mut dyn Manifest, rewrite: &SpecRewrite) -> Result<(), GraphError> {
    handle.update_dependency_spec(
        &rewrite.key.name,
        rewrite.key.kind.unwrap_or(DepKind::Runtime),
        &rewrite.key.locator,
        rewrite.to.clone(),
    )?;
    Ok(())
}

/// The root manifest of each Cargo workspace the plan writes into. Each has its own `Cargo.lock` beside it.
fn touched_cargo_workspaces(root: &Path, plan: &VersionPlan) -> Result<BTreeSet<PathBuf>, GraphError> {
    let mut workspaces = BTreeSet::new();
    for write in plan.bumps.iter().flat_map(|bump| &bump.writes) {
        if let VersionWriteTarget::CargoWorkspacePackage { root_manifest } = write {
            workspaces.insert(root_manifest.clone());
        }
    }
    for rewrite in &plan.rewrites {
        if let DepWriteTarget::CargoWorkspaceDependency { root_manifest } = &rewrite.key.target {
            workspaces.insert(root_manifest.clone());
        }
    }
    let members = written_manifests(plan);
    let mut reads = callisto_manifests::WorkspaceReads::default();
    for member in members {
        if ManifestFormat::from_path(member) == Ok(ManifestFormat::CargoToml) {
            workspaces.insert(callisto_manifests::cargo_workspace_of(&mut reads, root, member)?);
        }
    }
    if workspaces.is_empty() {
        // Nothing names a workspace: a Cargo package was bumped without a manifest write of its own.
        workspaces.insert(PathBuf::from("Cargo.toml"));
    }
    Ok(workspaces)
}

/// Every manifest, other than a Cargo workspace root, the plan writes to.
fn written_manifests(plan: &VersionPlan) -> Vec<&Path> {
    let mut manifests: Vec<&Path> = Vec::new();
    for write in plan.bumps.iter().flat_map(|bump| &bump.writes) {
        if let VersionWriteTarget::Manifest(path) = write {
            manifests.push(path);
        }
    }
    for rewrite in &plan.rewrites {
        if let DepWriteTarget::Manifest(path) = &rewrite.key.target {
            manifests.push(path);
        }
    }
    manifests.extend(plan.platform_writes.iter().map(|write| write.manifest.as_path()));
    manifests.extend(plan.optional_dep_updates.iter().map(|update| update.manifest.as_path()));
    manifests
}

/// The lockfile beside a Cargo workspace root manifest.
fn cargo_lockfile(root_manifest: &Path) -> PathBuf {
    root_manifest.with_file_name("Cargo.lock")
}

/// The ecosystems a plan touches, so only their lockfiles are refreshed and staged. Staging
/// the lockfile of an untouched ecosystem could sweep up unrelated user changes.
fn active_ecosystems(plan: &VersionPlan) -> HashSet<Ecosystem> {
    let of_manifest = |path: &Path| ManifestFormat::from_path(path).ok().map(|fmt| fmt.ecosystem());
    let mut active = HashSet::new();
    for bump in &plan.bumps {
        active.extend(bump.package.ecosystem());
        for write in &bump.writes {
            active.extend(match write {
                VersionWriteTarget::CargoWorkspacePackage { .. } => Some(Ecosystem::Cargo),
                VersionWriteTarget::Manifest(path) => of_manifest(path),
            });
        }
    }
    for rewrite in &plan.rewrites {
        active.extend(match &rewrite.key.target {
            DepWriteTarget::CargoWorkspaceDependency { .. } => Some(Ecosystem::Cargo),
            DepWriteTarget::Manifest(path) => of_manifest(path),
        });
    }
    active.extend(
        plan.platform_writes
            .iter()
            .filter_map(|write| of_manifest(&write.manifest)),
    );
    active.extend(
        plan.optional_dep_updates
            .iter()
            .filter_map(|update| of_manifest(&update.manifest)),
    );
    active
}

/// Regenerates the lockfile of each active ecosystem with the ecosystem's own tool. For Python,
/// exactly one lockfile is refreshed, in uv, poetry, pdm order.
fn refresh_lockfiles<R: CommandRunner>(
    runner: &R,
    root: &Path,
    cargo_workspaces: &BTreeSet<PathBuf>,
    pypi_refreshes: &[(PathBuf, Refresh)],
    lockfile_dirs: &LockfileDirs,
) -> Result<Vec<LockfileRefreshResult>, GraphError> {
    let mut refresh_results: Vec<LockfileRefreshResult> = Vec::new();

    for workspace in cargo_workspaces {
        let lockfile = cargo_lockfile(workspace);
        refresh_results.push(run_lockfile_refresh(
            runner,
            &root.join(workspace.parent().unwrap_or(Path::new(""))),
            &lockfile.to_string_lossy(),
            "cargo",
            &["update", "--workspace"],
        )?);
    }

    for (dir, (file, program, args)) in pypi_refreshes {
        refresh_results.push(refresh_in(runner, root, dir, file, program, args)?);
    }

    for dir in &lockfile_dirs.npm {
        for (file, manager, args) in npm_lockfile_refreshes(root, dir)? {
            refresh_results.push(refresh_in(runner, root, dir, file, manager.program(), args)?);
        }
    }

    Ok(refresh_results)
}

type Refresh = (&'static str, &'static str, &'static [&'static str]);

/// For Python exactly one lockfile is refreshed per directory, in this order.
const PYPI_REFRESH: [Refresh; 3] = [
    ("uv.lock", "uv", &["lock"]),
    // Keeps locked choices from Poetry 2 on; Poetry 1 would update them, hence `REQUIRED_POETRY`.
    ("poetry.lock", "poetry", &["lock"]),
    ("pdm.lock", "pdm", &["lock", "--update-reuse"]),
];

const REQUIRED_POETRY: &str = ">=2";

/// The Python lockfile refreshed in each of `lockfile_dirs.pypi`, checked before the first write: a refresh through
/// Poetry needs Poetry 2 or later.
///
/// # Errors
///
/// `poetry --version` could not run, or reports a version below [`REQUIRED_POETRY`].
fn pypi_lockfile_refreshes<R: CommandRunner>(
    runner: &R,
    root: &Path,
    lockfile_dirs: &LockfileDirs,
) -> Result<Vec<(PathBuf, Refresh)>, GraphError> {
    let mut found = Vec::new();
    for dir in &lockfile_dirs.pypi {
        for refresh in PYPI_REFRESH {
            if path_exists(root, &dir.join(refresh.0))? {
                found.push((dir.clone(), refresh));
                break;
            }
        }
    }
    if let Some((dir, (_, program, _))) = found.iter().find(|(_, (_, program, _))| *program == "poetry") {
        let output = runner.run(program, &["--version"], &root.join(dir))?;
        if !output.success() {
            return Err(GraphError::Command(CommandError::Failed {
                program: program.to_string(),
                output,
            }));
        }
        callisto_model::check_version(program, &output.stdout, REQUIRED_POETRY)?;
    }
    Ok(found)
}

type NpmRefresh = (&'static str, NpmPackageManager, &'static [&'static str]);

/// Each npm-family lockfile present is refreshed independently, but bun's two spellings only once.
const NPM_REFRESH: [NpmRefresh; 5] = [
    (
        "package-lock.json",
        NpmPackageManager::Npm,
        &["install", "--package-lock-only", "--ignore-scripts"],
    ),
    (
        "pnpm-lock.yaml",
        NpmPackageManager::Pnpm,
        &["install", "--lockfile-only"],
    ),
    (
        "yarn.lock",
        NpmPackageManager::Yarn,
        &["install", "--mode", "update-lockfile"],
    ),
    ("bun.lock", NpmPackageManager::Bun, &["install", "--lockfile-only"]),
    ("bun.lockb", NpmPackageManager::Bun, &["install", "--lockfile-only"]),
];

/// The lockfile refreshes `callisto version` runs in the npm workspace `dir` (relative to `root`), in order.
pub(crate) fn npm_lockfile_refreshes(root: &Path, dir: &Path) -> Result<Vec<NpmRefresh>, GraphError> {
    let mut found: Vec<NpmRefresh> = Vec::new();
    for refresh in NPM_REFRESH {
        if !found.iter().any(|(_, manager, _)| *manager == refresh.1) && path_exists(root, &dir.join(refresh.0))? {
            found.push(refresh);
        }
    }
    Ok(found)
}

/// Runs the refresh of `dir/file` in `dir`, reporting the lockfile by its path from the workspace root.
fn refresh_in<R: CommandRunner>(
    runner: &R,
    root: &Path,
    dir: &Path,
    file: &str,
    program: &str,
    args: &[&str],
) -> Result<LockfileRefreshResult, GraphError> {
    run_lockfile_refresh(
        runner,
        &root.join(dir),
        &dir.join(file).to_string_lossy(),
        program,
        args,
    )
}

/// The workspace directories, relative to the workspace root, whose npm-family and Python lockfiles the plan's writes
/// affect: each package's owning workspace, so one below the root keeps its own.
#[derive(Default)]
struct LockfileDirs {
    npm: BTreeSet<PathBuf>,
    pypi: BTreeSet<PathBuf>,
}

fn lockfile_dirs(
    root: &Path,
    plan: &VersionPlan,
    active_ecosystems: &HashSet<Ecosystem>,
) -> Result<LockfileDirs, GraphError> {
    let mut dirs = LockfileDirs::default();
    for manifest in written_manifests(plan) {
        match ManifestFormat::from_path(manifest)
            .ok()
            .map(|format| format.ecosystem())
        {
            Some(Ecosystem::Npm) => {
                dirs.npm.insert(npm_workspace_dir(root, package_dir_of(manifest))?);
            }
            Some(Ecosystem::Pypi) => {
                dirs.pypi.insert(python_workspace_dir(root, package_dir_of(manifest))?);
            }
            _ => {}
        }
    }
    // A plan that names an ecosystem but writes none of its manifests refreshes the workspace root's lockfile.
    if active_ecosystems.contains(&Ecosystem::Npm) && dirs.npm.is_empty() {
        dirs.npm.insert(PathBuf::new());
    }
    if active_ecosystems.contains(&Ecosystem::Pypi) && dirs.pypi.is_empty() {
        dirs.pypi.insert(PathBuf::new());
    }
    Ok(dirs)
}

/// The directory of a package whose manifest is `manifest`.
fn package_dir_of(manifest: &Path) -> &Path {
    manifest.parent().unwrap_or(Path::new(""))
}

/// Maps a non-zero exit to `GraphError::LockfileRefreshFailed`, an exec failure to `GraphError::Command`.
fn run_lockfile_refresh<R: CommandRunner>(
    runner: &R,
    root: &Path,
    filename: &str,
    program: &str,
    args: &[&str],
) -> Result<LockfileRefreshResult, GraphError> {
    let refresh_command = format!("{program} {}", args.join(" "));
    let out = runner.run(program, args, root)?;
    if !out.success() {
        return Err(GraphError::LockfileRefreshFailed {
            filename: PathBuf::from(filename),
            refresh_command,
            output: out,
        });
    }
    Ok(LockfileRefreshResult {
        filename: PathBuf::from(filename),
        refresh_command,
    })
}

mod preflight;

#[cfg(test)]
mod tests;
