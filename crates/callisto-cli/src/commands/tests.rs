use callisto_model::{Diagnostic, DiagnosticCode, DiagnosticSeverity};

use super::abort_on_graph_errors;

fn strict_diagnostic() -> Diagnostic {
    Diagnostic {
        code: DiagnosticCode::RangeNotRoundTrippable,
        severity: DiagnosticSeverity::Warning,
        message: "graph warning a -> b".to_string(),
        package: None,
        path: None,
        error_under_strict: true,
        governed_by: None,
    }
}

/// Without `--strict`, a `Strict`-tagged warning stays a warning, so
/// `snapshot` must proceed rather than abort.
#[test]
fn without_strict_warning_diagnostics_stay_unescalated() {
    let diags = vec![strict_diagnostic()];
    assert!(abort_on_graph_errors(&diags, false).is_ok());
}

#[test]
fn strict_escalates_and_aborts_naming_the_diagnostic() {
    let diags = vec![strict_diagnostic()];
    let err = abort_on_graph_errors(&diags, true).unwrap_err();
    assert!(err.to_string().contains("graph warning a -> b"));
}
