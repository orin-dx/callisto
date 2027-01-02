use std::process::ExitCode;

use callisto_graph::commands::MatrixOptions;

use crate::cli::{GlobalArgs, MatrixArgs, OutputFormat};
use crate::error::CliError;
use crate::output::emit_report;
use crate::render;
use crate::runner::CliCommandRunner;
use crate::workspace::load_workspace;

pub fn handle(args: MatrixArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let runner = CliCommandRunner;
    let ws = load_workspace(global, &runner)?;

    let opts = MatrixOptions {
        package: args.package.clone(),
        napi_crates: true,
    };
    let report = callisto_graph::commands::matrix(&ws, &opts)?;

    match global.format {
        OutputFormat::Json => emit_report(&mut crate::output::stdout(), &report, global.dry_run)?,
        OutputFormat::Text => render::render_matrix(&report, &mut crate::color::stdout())?,
    }

    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
