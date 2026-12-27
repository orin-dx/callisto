use std::process::ExitCode;

use callisto_graph::apply::{apply_version_plan, ApplyOptions};
use callisto_model::ApplyPermit;

use crate::cli::{GlobalArgs, OutputFormat, SnapshotArgs};
use crate::commands::abort_on_graph_errors;
use crate::error::CliError;
use crate::output::{emit_line, emit_report};
use crate::render;
use crate::runner::CliCommandRunner;
use crate::workspace::load_workspace;

pub fn handle(args: SnapshotArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let runner = CliCommandRunner;
    let ws = load_workspace(global, &runner)?;

    // Promote graph diagnostics per
    // `--strict` and abort before touching any files.
    abort_on_graph_errors(ws.graph.diagnostics(), args.strict)?;

    let (plan, report) = callisto_graph::commands::plan_snapshot(&ws, &args.tag)?;

    // Every package converges on the same synthetic version, so each ecosystem's lockfile must
    // refresh too -- otherwise a stale lockfile fails `--locked` resolution right after the snapshot.
    let apply_opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: true,
    };

    if let Some(permit) = ApplyPermit::granted_unless_dry_run(global.dry_run) {
        apply_version_plan(&ws.root, &plan, &runner, &apply_opts, &permit)?;
    }

    match global.format {
        OutputFormat::Json => emit_report(&mut crate::output::stdout(), &report, global.dry_run)?,
        OutputFormat::Text => {
            if global.dry_run {
                emit_line("[DRY-RUN] Snapshot preview (no files modified):")?;
            }
            render::render_snapshot(&report, &ws.config, &mut crate::output::stdout())?;
        }
    }

    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
