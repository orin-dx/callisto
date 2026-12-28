use std::fs;
use std::path::Path;
use std::process::ExitCode;

use callisto_graph::GraphError;
use callisto_model::format::{
    parse_pre_json, write_pre_json, write_pre_json_preserving, PreJsonError, PreMode, PreState,
};
use callisto_model::vcs::GitAccess;
use callisto_model::{ApplyPermit, CommandRunner, PreReport, SCHEMA_VERSION};

use crate::cli::{GlobalArgs, OutputFormat, PreArgs};
use crate::error::CliError;
use crate::output::{emit_line, emit_report, log_line};
use crate::runner::CliCommandRunner;
use crate::workspace::load_workspace;

/// Extracted from [`handle`] so a fake [`CommandRunner`] can exercise the `git add` without shelling out for real.
fn stage_pre_json(
    runner: &dyn CommandRunner,
    root: &Path,
    rel_path: &Path,
    permit: &ApplyPermit,
) -> Result<(), CliError> {
    GitAccess::new(root, runner).stage_paths(&[rel_path], permit)?;
    Ok(())
}

/// A baseline that fits no version grammar is a malformed owned baseline (E114), as in `version`; other damage is E212.
fn parse_existing_pre_json(text: &str) -> Result<PreState, CliError> {
    parse_pre_json(text).map_err(|error| match error {
        PreJsonError::InvalidInitialVersion { .. } => CliError::Graph(GraphError::PreJson(error)),
        other => CliError::PreJson(other),
    })
}

/// Mirrors `add`'s dry-run preview so both commands report the not-yet-written content the same way.
fn preview(global: &GlobalArgs, mode: &str, tag: &str, rel_path: &Path, content: &str) -> Result<(), CliError> {
    let rel_str = rel_path.to_string_lossy();
    match global.format {
        OutputFormat::Json => {
            let report = PreReport {
                schema_version: SCHEMA_VERSION,
                mode: mode.to_string(),
                tag: tag.to_string(),
                path: Some(rel_str.into_owned()),
                content: Some(content.to_string()),
                diagnostics: vec![],
            };
            emit_report(&mut crate::output::stdout(), &report, true)?;
        }
        OutputFormat::Text => {
            emit_line(&format!(
                "[DRY-RUN] Would write {rel_str} (no files written)\n\n{content}"
            ))?;
        }
    }
    Ok(())
}

/// Handles the `pre enter` and `pre exit` subcommands.
///
/// `pre enter` writes `.changeset/pre.json` with the supplied tag and a snapshot
/// of current package versions. `pre exit` updates an existing `pre.json`'s mode
/// to `exit`. Under `--dry-run`, neither subcommand writes any file; instead the
/// would-be content is rendered to stdout.
///
/// # Errors
///
/// Returns [`CliError::PreAlreadyActive`] if `enter` runs while `pre.json`'s mode
/// is already `pre`, and [`CliError::PreNotActive`] if `exit` runs with no
/// `pre.json` on disk. Otherwise returns [`CliError::Io`] if reading an existing
/// `pre.json` fails, or if any write fails (`enter` subcommand on a real run).
pub fn handle(args: PreArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let runner = CliCommandRunner;
    let permit = ApplyPermit::granted_unless_dry_run(global.dry_run);

    match args {
        PreArgs::Enter { tag } => {
            // Reject an empty tag before any workspace I/O.
            if tag.trim().is_empty() {
                return Err(CliError::PreTagEmpty);
            }
            callisto_graph::commands::validate_tag(&tag, true)?;

            let ws = load_workspace(global, &runner)?;

            // Reject re-entering only while a cycle is actually active (mode `pre`); a `pre.json` left
            // behind in `exit` mode is a finished cycle, so entering starts a new one from where it
            // left off instead of erroring on a file that merely still exists on disk.
            let rel_pre_path = ws.config.pre_json_path();
            let pre_path = ws.root.join(&rel_pre_path);
            let pre_dir = pre_path.parent().unwrap_or(&ws.root).to_path_buf();
            let existing_text = callisto_model::strict_fs::read_optional(&pre_path).map_err(|source| CliError::Io {
                source,
                path: Some(pre_path.clone()),
            })?;
            let text = if let Some(existing_text) = existing_text {
                let existing = parse_existing_pre_json(&existing_text)?;
                if existing.mode == PreMode::Pre {
                    return Err(CliError::PreAlreadyActive);
                }
                let existing = ws.resolve_pre_state_from_json(existing, &existing_text)?;
                // Re-entering after `exit` carries the same initial-versions baseline and recorded
                // changesets forward under the new tag, matching a resumed rather than a fresh cycle.
                let pre_state = PreState {
                    mode: PreMode::Pre,
                    tag: tag.clone(),
                    ..existing
                };
                write_pre_json_preserving(&pre_state, &existing_text)
            } else {
                let initial = ws.initial_versions()?;
                let mut snapshot = indexmap::IndexMap::new();
                for (k, v) in initial {
                    snapshot.insert(k, v);
                }
                let pre_state = PreState::entering(tag.clone(), snapshot);
                write_pre_json(&pre_state)
            };

            let Some(permit) = permit else {
                preview(global, "pre", &tag, &rel_pre_path, &text)?;
                return Ok(ExitCode::SUCCESS);
            };

            fs::create_dir_all(&pre_dir)?;
            callisto_model::atomic::atomic_write(&pre_path, &text, &permit)?;

            // Stage pre.json so it is included in the next commit.
            stage_pre_json(&runner, &ws.root, &rel_pre_path, &permit)?;

            match global.format {
                OutputFormat::Json => {
                    let report = PreReport {
                        schema_version: SCHEMA_VERSION,
                        mode: "pre".to_string(),
                        tag: tag.clone(),
                        path: None,
                        content: None,
                        diagnostics: vec![],
                    };
                    emit_report(&mut crate::output::stdout(), &report, false)?;
                }
                OutputFormat::Text => {
                    log_line(global.format, &format!("Entered pre mode with tag `{tag}`"))?;
                }
            }
        }
        PreArgs::Exit => {
            let start = dunce::canonicalize(&global.cwd).map_err(|source| CliError::Io {
                source,
                path: Some(global.cwd.clone()),
            })?;
            let root = callisto_graph::locate::find_workspace_root(&start, &runner)?;
            let config = callisto_graph::load_config(&root)?;
            let rel_pre_path = config.pre_json_path();
            let pre_path = root.join(&rel_pre_path);

            let text = callisto_model::strict_fs::read_optional(&pre_path)
                .map_err(|source| CliError::Io {
                    source,
                    path: Some(pre_path.clone()),
                })?
                .ok_or(CliError::PreNotActive)?;
            let mut pre_state = parse_existing_pre_json(&text)?;

            // Reject double-exit.
            if pre_state.mode == PreMode::Exit {
                return Err(CliError::PreAlreadyExited);
            }

            let ws = load_workspace(global, &runner)?;
            pre_state = ws.resolve_pre_state_from_json(pre_state, &text)?;
            pre_state.mode = PreMode::Exit;

            let updated = write_pre_json_preserving(&pre_state, &text);

            let Some(permit) = permit else {
                preview(global, "exit", &pre_state.tag, &rel_pre_path, &updated)?;
                return Ok(ExitCode::SUCCESS);
            };

            callisto_model::atomic::atomic_write(&pre_path, &updated, &permit)?;

            // Mutates the same tracked file `pre enter` created, so it must be staged the same way.
            stage_pre_json(&runner, &root, &rel_pre_path, &permit)?;

            match global.format {
                OutputFormat::Json => {
                    let report = PreReport {
                        schema_version: SCHEMA_VERSION,
                        mode: "exit".to_string(),
                        tag: pre_state.tag.clone(),
                        path: None,
                        content: None,
                        diagnostics: vec![],
                    };
                    emit_report(&mut crate::output::stdout(), &report, false)?;
                }
                OutputFormat::Text => {
                    log_line(global.format, "Exiting pre mode")?;
                }
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
