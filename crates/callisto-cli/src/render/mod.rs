use std::io;

use callisto_graph::config::ResolvedConfig;
use callisto_model::{ComposePrBodyReport, InitReport, SnapshotReport, StatusReport, VersionReport};

pub mod attribution;
pub mod diff;

/// `cfg` is `Some` only for report kinds that can actually carry a populated
/// `governed_by` today (currently just `VersionReport`, via [`render_version`]);
/// every other caller passes `None` so this stays a no-op for them rather than
/// forcing every render function to thread a `ResolvedConfig` it has no
/// governed diagnostic to attribute.
pub fn render_diagnostics<W: io::Write>(
    diagnostics: &[callisto_model::Diagnostic],
    cfg: Option<&ResolvedConfig>,
    w: &mut W,
) -> io::Result<()> {
    if !diagnostics.is_empty() {
        writeln!(w, "\nDiagnostics:")?;
        for d in diagnostics {
            writeln!(w, "  [{}] {}", d.severity, d.message)?;
            if let (Some(cfg), Some(key)) = (cfg, d.governed_by.as_ref()) {
                writeln!(w, "    {}", attribution::attribution_line(key, cfg))?;
            }
        }
    }
    Ok(())
}

/// `use_color` is the one color/table decision ([`crate::color::enabled`]):
/// box-drawing table formatting renders only alongside color, never independently.
pub fn render_status<W: io::Write>(report: &StatusReport, use_color: bool, w: &mut W) -> io::Result<()> {
    writeln!(w, "Status:")?;
    if use_color {
        render_status_table(report, w)?;
    } else {
        for pkg in &report.packages {
            writeln!(
                w,
                "  {} {} (pending: {})",
                pkg.package.display_name(),
                pkg.current_version.raw(),
                status_severity_label(pkg)
            )?;
        }
    }
    // The exit code gates on errors only, so the summary line and the JSON `pending` count show pending state.
    writeln!(w, "{} package(s) pending", report.pending)?;
    render_diagnostics(&report.diagnostics, None, w)
}

fn status_severity_label(pkg: &callisto_model::StatusPackageRecord) -> String {
    pkg.pending_severity
        .map(|s| s.to_string())
        .unwrap_or_else(|| "none".to_string())
}

fn render_status_table<W: io::Write>(report: &StatusReport, w: &mut W) -> io::Result<()> {
    use comfy_table::{presets::UTF8_FULL, Cell, Color, Table};

    let mut table = Table::new();
    // Our `use_color` gate is the sole authority -- never let comfy-table's own
    // TTY probe override it, so a forced/piped stdout still renders styled.
    table.force_no_tty().enforce_styling();
    table.load_style(UTF8_FULL);
    table.set_header(vec!["Package", "Version", "Pending"]);
    for pkg in &report.packages {
        let severity = status_severity_label(pkg);
        let cell = match pkg.pending_severity {
            Some(_) => Cell::new(severity).fg(Color::Yellow),
            None => Cell::new(severity).fg(Color::DarkGrey),
        };
        table.add_row(vec![
            Cell::new(pkg.package.display_name()),
            Cell::new(pkg.current_version.raw()),
            cell,
        ]);
    }
    writeln!(w, "{table}")
}

/// `cfg` is the resolved config that produced `report`: callisto prints the attribution line ("governed by ...") beneath any bump or
/// diagnostic whose default could defensibly have gone the other way, and
/// only the caller's already-resolved config has the value and provenance
/// that line needs (`callisto-graph` deliberately carries only the `ConfigKey`
/// in the report itself; see `render::attribution`).
pub fn render_version<W: io::Write>(report: &VersionReport, cfg: &ResolvedConfig, w: &mut W) -> io::Result<()> {
    writeln!(w, "Version Plan:")?;
    for bump in &report.bumps {
        writeln!(
            w,
            "  {} {} → {}",
            bump.package.display_name(),
            bump.from.raw(),
            bump.to.raw()
        )?;
        if let Some(key) = bump.governed_by.as_ref() {
            writeln!(w, "    {}", attribution::attribution_line(key, cfg))?;
        }
    }
    render_diagnostics(&report.diagnostics, Some(cfg), w)
}

pub fn render_snapshot<W: io::Write>(report: &SnapshotReport, cfg: &ResolvedConfig, w: &mut W) -> io::Result<()> {
    writeln!(w, "Snapshot Tag: {}", report.snapshot_tag)?;
    for bump in &report.bumps {
        writeln!(
            w,
            "  {} {} → {}",
            bump.package.display_name(),
            bump.from.raw(),
            bump.to.raw()
        )?;
    }
    render_diagnostics(&report.diagnostics, Some(cfg), w)
}

pub fn render_compose_pr_body<W: io::Write>(report: &ComposePrBodyReport, w: &mut W) -> io::Result<()> {
    write!(w, "{}", report.body)?;
    Ok(())
}

pub fn render_init<W: io::Write>(report: &InitReport, w: &mut W) -> io::Result<()> {
    // `init --workflow` on an existing config writes only the workflow, so the config is not always the lead.
    let lead = if report.files.contains(&report.config_path) {
        &report.config_path
    } else {
        match report.files.first() {
            Some(file) => file,
            None => return Ok(()),
        }
    };
    match (report.initialized, lead == &report.config_path) {
        (true, true) => writeln!(w, "Initialized callisto configuration at {}", lead.display())?,
        (true, false) => writeln!(w, "Wrote {}", lead.display())?,
        (false, _) => writeln!(w, "[DRY-RUN] Would write {} (no files written)", lead.display())?,
    }
    for file in report.files.iter().filter(|file| *file != lead) {
        writeln!(w, "  {}", file.display())?;
    }
    Ok(())
}

pub fn render_matrix<W: io::Write>(report: &callisto_model::MatrixReport, w: &mut W) -> io::Result<()> {
    writeln!(w, "Matrix:")?;

    if report.platform_targets.is_empty() && report.runtime_versions.is_empty() {
        writeln!(w, "  (no platform targets or runtime-version constraints declared)")?;
    }

    for (pkg, group) in &report.platform_targets {
        writeln!(w, "  {pkg} [{} <- {}]:", group.kind, group.source)?;
        for t in &group.targets {
            writeln!(
                w,
                "    {:<32} abi={:<8} runner={:<14} cross={:<5} artifact={}",
                t.triple,
                t.abi.as_deref().unwrap_or("-"),
                t.host_runner,
                t.use_cross,
                t.artifact_name
            )?;
        }
    }

    for (pkg, entries) in &report.runtime_versions {
        for e in entries {
            writeln!(w, "  {pkg} [{}] {} = {}", e.ecosystem, e.field, e.range)?;
        }
    }

    render_diagnostics(&report.diagnostics, None, w)
}

#[cfg(test)]
mod tests;
