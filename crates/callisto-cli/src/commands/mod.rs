pub mod add;
pub mod completions;
pub mod compose_pr_body;
pub mod init;
pub mod matrix;
pub mod pre;
pub mod release;
pub mod release_pr;
pub mod schema;
pub mod snapshot;
pub mod status;
pub mod version;

/// Escalates workspace graph diagnostics per `strict` (via
/// `callisto_graph::commands::escalate`) and errors out naming every
/// diagnostic that is `Error` severity afterward.
///
/// Used by `snapshot`, which must abort *before* touching any
/// files/tags on an error diagnostic -- unlike `status`/`version`,
/// which fold escalated diagnostics into their report and gate on exit code
/// instead of an `Err`.
pub(crate) fn abort_on_graph_errors(
    diagnostics: &[callisto_model::Diagnostic],
    strict: bool,
) -> Result<(), crate::error::CliError> {
    let mut diags = diagnostics.to_vec();
    callisto_graph::commands::escalate(&mut diags, strict);

    let messages: Vec<String> = diags
        .iter()
        .filter(|d| d.severity == callisto_model::DiagnosticSeverity::Error)
        .map(|d| d.message.clone())
        .collect();

    if messages.is_empty() {
        Ok(())
    } else {
        Err(crate::error::CliError::StrictDiagnosticsPresent { messages })
    }
}

#[cfg(test)]
mod tests;
