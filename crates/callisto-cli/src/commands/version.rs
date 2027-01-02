use std::process::ExitCode;

use callisto_graph::apply::{apply_version_plan, ApplyOptions, ApplyOutcome};
use callisto_graph::commands::VersionOptions;
use callisto_graph::resolver::ManifestWalkResolver;
use callisto_graph::GraphError;
use callisto_model::vcs::VERSION_CHECKPOINT;
use callisto_model::{ApplyPermit, DiagnosticSeverity};

use crate::cli::{GlobalArgs, OutputFormat, VersionArgs};
use crate::commands::release::workspace_decision_path;
use crate::error::CliError;
use crate::output::{emit_line, emit_report};
use crate::render;
use crate::runner::CliCommandRunner;
use crate::workspace::load_workspace;

/// A throwaway worktree of the checkpoint, removed when dropped so no exit path leaves one registered.
struct ResumeTree<'g, 'r> {
    git: &'g callisto_model::vcs::GitAccess<'r>,
    tree: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for ResumeTree<'_, '_> {
    fn drop(&mut self) {
        self.git.remove_worktree(&self.tree).ok();
    }
}

/// Checks the checkpoint out in a throwaway worktree and loads the workspace there.
fn open_checkpoint_tree<'g, 'r>(
    git: &'g callisto_model::vcs::GitAccess<'r>,
    checkpoint: &callisto_model::vcs::Checkpoint,
    runner: &'r CliCommandRunner,
    global: &GlobalArgs,
) -> Result<
    (
        ResumeTree<'g, 'r>,
        callisto_graph::Workspace<'r, CliCommandRunner, ManifestWalkResolver>,
    ),
    CliError,
> {
    let dir = tempfile::tempdir().map_err(|source| CliError::Io { source, path: None })?;
    let tree = dir.path().join("tree");
    git.add_checkpoint_worktree(VERSION_CHECKPOINT, &tree, &checkpoint.facts.head)
        .map_err(GraphError::from)?;
    let resume = ResumeTree { git, tree, _dir: dir };
    let prefix = git.root_prefix().map_err(GraphError::from)?;
    let scratch = load_workspace(
        &GlobalArgs {
            cwd: resume.tree.join(prefix),
            ..global.clone()
        },
        runner,
    )?;
    Ok((resume, scratch))
}

pub fn handle(args: VersionArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    if args.diff && (!global.dry_run || global.format == OutputFormat::Json) {
        // Checked here rather than via clap `requires` so `--dry-run` works both before and after `version`.
        use clap::CommandFactory;
        let mut cmd = crate::cli::Cli::command();
        let sub = cmd
            .find_subcommand_mut("version")
            .expect("version subcommand is registered");
        let err = if global.dry_run {
            sub.error(
                clap::error::ErrorKind::ArgumentConflict,
                "--diff prints text and cannot be used with --format json",
            )
        } else {
            sub.error(
                clap::error::ErrorKind::MissingRequiredArgument,
                "the following required arguments were not provided:\n  --dry-run",
            )
        };
        crate::output::advise(&mut std::io::stderr(), format_args!("{err}"));
        return Ok(ExitCode::from(2));
    }

    if global.dry_run {
        for (flag, set) in [
            ("emit-decision", args.emit_decision.is_some()),
            ("emit-preview", args.emit_preview.is_some()),
        ] {
            if set {
                return Err(CliError::VersionEmitDryRun { flag });
            }
        }
    }

    let runner = CliCommandRunner;
    let ws = load_workspace(global, &runner)?;

    let inference = callisto_graph::infer::CommitInference;
    let opts = VersionOptions {
        strict: args.strict,
        allow_empty_changesets: false,
    };

    // An interrupted run left its inputs at the checkpoint (ADR 13): plan from them, or refuse if they changed.
    // No commits, or a repository chosen through GIT_DIR and friends (the scratch checkout would act on the real
    // one): no checkpoint, and `version` behaves as it did before.
    let git = ws.git_access();
    let repository_selected = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    let facts = match git.resolve_commit("HEAD").map_err(GraphError::from)? {
        Some(_) if !repository_selected => Some(
            git.checkpoint_facts(env!("CARGO_PKG_VERSION"))
                .map_err(GraphError::from)?,
        ),
        _ => None,
    };
    let checkpoint = match &facts {
        Some(_) => git.checkpoint(VERSION_CHECKPOINT).map_err(GraphError::from)?,
        None => None,
    };
    let (resume_tree, checkpoint_ws) = match &checkpoint {
        Some(checkpoint) => {
            let (tree, scratch) = open_checkpoint_tree(git, checkpoint, &runner, global)?;
            (Some(tree), Some(scratch))
        }
        None => (None, None),
    };
    let plan_ws = checkpoint_ws.as_ref().unwrap_or(&ws);

    // A resume plans with the date the interrupted run used, so its changelog sections all carry one date.
    let date = match &checkpoint {
        Some(checkpoint) if !checkpoint.date.is_empty() => checkpoint.date.clone(),
        _ => today_utc(),
    };
    let plan = callisto_graph::commands::plan_version_dated(plan_ws, &inference, &opts, Some(&date))?;

    // Without a checkpoint, refuses when disk already shows a bump HEAD lacks while release inputs or staged version
    // state remain. With one, the inputs are checked below, once everything that reads the checkpoint's tree is built.
    if checkpoint.is_none() {
        callisto_graph::commands::check_partial_run(&ws)?;
    }

    // Escalated diagnostics (e.g. --strict on "no pending changesets") must fail before anything is written.
    let has_errors = plan.diagnostics.iter().any(|d| d.severity == DiagnosticSeverity::Error);

    let permit = ApplyPermit::granted_unless_dry_run(global.dry_run);

    // Derived before any write so an invalid plan fails early; written, decision first, only after apply succeeds.
    let mut emitted = Vec::new();
    if !has_errors {
        if let Some(path) = args.emit_decision.as_deref() {
            let decision = callisto_graph::commands::derive_release_decision(plan_ws, &plan)?;
            // Workspace-root-relative, not cwd-relative, so `git add -A` and a later `--decision` `git show` agree.
            let relative = workspace_decision_path(path, &ws.root)?;
            let content = serde_json::to_string_pretty(&decision).expect("release decision serializes") + "\n";
            emitted.push((ws.root.join(relative), content));
        }
        // Built from the plan before apply consumes the changesets it describes.
        if let Some(path) = args.emit_preview.as_deref() {
            let preview = callisto_graph::release_preview::build_release_preview_in(plan_ws, &plan)?;
            let content = serde_json::to_string_pretty(&preview).expect("release preview serializes") + "\n";
            emitted.push((global.resolve_file_arg(path), content));
        }
    }

    // A resume must start from this workspace's checkpoint at the same `HEAD`, tags and Callisto; a dry run refuses
    // exactly where the real run would.
    if let (Some(scratch), Some(checkpoint), Some(facts), false) = (&checkpoint_ws, &checkpoint, &facts, has_errors) {
        let changes = callisto_graph::commands::resume_identity_changes(&ws, scratch, checkpoint, facts)?;
        if !changes.is_empty() {
            return Err(GraphError::CheckpointInputsChanged { changes }.into());
        }
    }

    // After the identity check: a resume whose tags changed must be told how to give up its checkpoint.
    callisto_graph::commands::check_versions_untagged(plan_ws, &plan)?;

    // It must also hold some of the interrupted run's own writes. The plan is applied in the checkpoint's scratch
    // worktree to learn what a finished run leaves, which takes the run's own permit and writes only there; a dry run
    // has no permit, so it reports the plan without verifying the files.
    if let (Some(scratch), Some(checkpoint), Some(permit), false) =
        (&checkpoint_ws, &checkpoint, permit.as_ref(), has_errors)
    {
        // A finished run leaves its emitted files too, so one inside the workspace is its own output, not an edited input.
        // One outside it, `..` and symlinks resolved, is no input at all and is not simulated.
        for (full_path, content) in &emitted {
            if let Ok(relative) = workspace_decision_path(full_path, &ws.root) {
                write_emitted(&scratch.root.join(relative), content, permit)?;
            }
        }
        let changes = callisto_graph::commands::resume_input_changes(&ws, scratch, checkpoint, &plan, &runner, permit)?;
        if !changes.is_empty() {
            return Err(GraphError::CheckpointInputsChanged { changes }.into());
        }
    }

    // The plan is in memory, so the checkpoint's worktree has done its job.
    drop(checkpoint_ws);
    drop(resume_tree);

    let apply_opts = ApplyOptions {
        refresh_lockfiles: !args.no_refresh_lockfiles,
        transient: false,
    };

    let applying = !has_errors && permit.is_some();
    // A plan that writes nothing has nothing to resume or discard.
    let writes = !callisto_graph::apply::written_paths(&plan).is_empty();
    let mut validated = None;
    if let (true, true, None, Some(facts), Some(permit)) = (applying, writes, &checkpoint, &facts, permit.as_ref()) {
        // A run that cannot start must leave no checkpoint behind, or the fix its error asks for is never honoured.
        validated = Some(callisto_graph::apply::validate_plan(
            &ws.root,
            &plan,
            &apply_opts,
            permit,
            &runner,
        )?);
        git.create_checkpoint(VERSION_CHECKPOINT, facts, &date)
            .map_err(GraphError::from)?;
    }

    let outcome = if has_errors {
        ApplyOutcome::default()
    } else {
        match (permit.as_ref(), validated) {
            (Some(permit), Some(validated)) => {
                callisto_graph::apply::apply_validated_plan(&ws.root, &plan, &runner, &apply_opts, permit, validated)?
            }
            (Some(permit), None) => apply_version_plan(&ws.root, &plan, &runner, &apply_opts, permit)?,
            (None, _) => ApplyOutcome::default(),
        }
    };

    if let Some(permit) = permit.as_ref() {
        for (full_path, content) in &emitted {
            write_emitted(full_path, content, permit)?;
        }
    }

    // Every effect, the emitted files included, has landed: the run is complete.
    if applying && facts.is_some() {
        git.delete_checkpoint(VERSION_CHECKPOINT).map_err(GraphError::from)?;
    }

    let planned_diffs = if global.dry_run && args.diff && global.format == OutputFormat::Text && !has_errors {
        Some(callisto_graph::apply::preview_version_plan(&ws.root, &plan)?)
    } else {
        None
    };

    let report = plan.to_report(&ws.report_ids(), outcome.lockfile_refresh_results);

    if global.dry_run && global.format == OutputFormat::Text {
        emit_line("[DRY-RUN] No files modified.\n")?;
    }

    match global.format {
        OutputFormat::Json => emit_report(&mut crate::output::stdout(), &report, global.dry_run)?,
        OutputFormat::Text => {
            render::render_version(&report, &ws.config, &mut crate::color::stdout())?;
            if let Some(diffs) = planned_diffs.filter(|diffs| !diffs.is_empty()) {
                use std::io::Write;
                let mut out = crate::color::stdout();
                writeln!(out)?;
                for diff in &diffs {
                    let rendered = render::diff::render_unified_diff(
                        &diff.original,
                        &diff.proposed,
                        &diff.path.display().to_string(),
                    );
                    write!(out, "{rendered}")?;
                }
            }
        }
    }

    // Mirrors the pattern in status.rs: diagnostics ride in the report so the
    // caller sees full detail before the non-zero exit.
    if has_errors {
        Ok(ExitCode::FAILURE)
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn write_emitted(path: &std::path::Path, content: &str, permit: &ApplyPermit) -> Result<(), CliError> {
    callisto_model::atomic::atomic_write(path, content, permit).map_err(|source| CliError::Io {
        source,
        path: Some(path.to_path_buf()),
    })
}

/// Today's UTC date as `YYYY-MM-DD`.
fn today_utc() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    utc_date(i64::try_from(seconds / 86_400).unwrap_or(0))
}

/// Howard Hinnant's civil-from-days: the proleptic Gregorian date of a day count since 1970-01-01.
fn utc_date(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests;
