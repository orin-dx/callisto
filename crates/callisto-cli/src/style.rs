//! The CLI's one visual vocabulary. Renderers always write styled text; the sink strips it where color is off, so the
//! layout is the same with and without color.

use callisto_model::{DiagnosticSeverity, Severity};
use clap::builder::styling::{AnsiColor, Style, Styles};

pub(crate) const HEADING: Style = Style::new().bold();
pub(crate) const NAME: Style = AnsiColor::Cyan.on_default();
pub(crate) const NEW: Style = AnsiColor::Green.on_default().bold();
pub(crate) const DIM: Style = Style::new().dimmed();
const WARNING: Style = AnsiColor::Yellow.on_default().bold();
pub(crate) const ERROR: Style = AnsiColor::Red.on_default().bold();
const INFO: Style = AnsiColor::Blue.on_default().bold();

/// `--help` colors, matching the reports.
pub(crate) const HELP: Styles = Styles::styled()
    .header(HEADING)
    .usage(HEADING)
    .literal(NAME)
    .placeholder(DIM);

/// `text` in `style`.
pub(crate) fn paint(style: Style, text: impl std::fmt::Display) -> String {
    format!("{style}{text}{style:#}")
}

/// `text` in `style`, then spaces up to `width` columns; padding stays outside the escape codes.
pub(crate) fn column(style: Style, text: &str, width: usize) -> String {
    let pad = width.saturating_sub(text.chars().count());
    format!("{}{:pad$}", paint(style, text), "")
}

/// The widest of `texts`, in characters.
pub(crate) fn width<'a>(texts: impl IntoIterator<Item = &'a str>) -> usize {
    texts.into_iter().map(|text| text.chars().count()).max().unwrap_or(0)
}

pub(crate) fn bump(severity: Option<Severity>) -> Style {
    match severity {
        Some(Severity::Major) => ERROR,
        Some(Severity::Minor) => WARNING,
        Some(Severity::Patch) => AnsiColor::Green.on_default(),
        Some(Severity::None) | None => DIM,
    }
}

/// `error:`, `warning:` or `info:`, as every diagnostic starts.
pub(crate) fn severity_label(severity: DiagnosticSeverity) -> String {
    let style = match severity {
        DiagnosticSeverity::Error => ERROR,
        DiagnosticSeverity::Warning => WARNING,
        DiagnosticSeverity::Info => INFO,
    };
    paint(style, format_args!("{severity}:"))
}
