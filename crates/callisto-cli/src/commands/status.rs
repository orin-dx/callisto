use std::process::ExitCode;

use callisto_graph::commands::StatusOptions;
use callisto_model::{DiagnosticSeverity, StatusReport};

use crate::cli::{GlobalArgs, OutputFormat, StatusArgs};
use crate::error::CliError;
use crate::output::emit_report;
use crate::render;
use crate::runner::CliCommandRunner;
use crate::workspace::load_workspace;

/// Whether a status report has any error-level diagnostic. Pending state
/// (`report.pending`) never factors in: `--check` is a conventional
/// errors-only gate, and a script that wants
/// pending state reads `status --format json`'s `pending` count instead.
pub(crate) fn has_error_diagnostics(report: &StatusReport) -> bool {
    report
        .diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error)
}

pub fn handle(args: StatusArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let runner = CliCommandRunner;
    let ws = load_workspace(global, &runner)?;

    let since_given = args.since.is_some();
    let opts = StatusOptions {
        strict: args.strict,
        since: args.since,
    };

    let inference = callisto_graph::infer::CommitInference;
    let report = callisto_graph::commands::status(&ws, &inference, &opts)?;

    match global.format {
        OutputFormat::Json => emit_report(&mut crate::output::stdout(), &report, global.dry_run)?,
        OutputFormat::Text => render::render_status(&report, crate::color::enabled(), &mut crate::color::stdout())?,
    }

    // `status()` applies --strict escalation before returning, and --since only adds errors.
    if (args.check || args.strict || since_given) && has_error_diagnostics(&report) {
        Ok(ExitCode::FAILURE)
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

#[cfg(test)]
mod tests;
