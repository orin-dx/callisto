use std::io;

use callisto_graph::config::ResolvedConfig;
use callisto_model::{ComposePrBodyReport, InitReport, SnapshotReport, StatusReport, VersionReport};
use clap::builder::styling::Style;

use crate::style;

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
        writeln!(w)?;
        for d in diagnostics {
            writeln!(w, "{} {}", style::severity_label(d.severity), d.message)?;
            if let (Some(cfg), Some(key)) = (cfg, d.governed_by.as_ref()) {
                writeln!(
                    w,
                    "  {}",
                    style::paint(style::DIM, attribution::attribution_line(key, cfg))
                )?;
            }
        }
    }
    Ok(())
}

pub fn render_status<W: io::Write>(report: &StatusReport, w: &mut W) -> io::Result<()> {
    let rows: Vec<_> = report
        .packages
        .iter()
        .map(|pkg| {
            let pending = pkg
                .pending_severity
                .map_or_else(|| "none".to_owned(), |s| s.to_string());
            (
                pkg.package.display_name(),
                pkg.current_version.raw(),
                pkg.pending_severity,
                pending,
            )
        })
        .collect();
    let names = style::width(rows.iter().map(|row| row.0.as_ref()).chain(["Package"]));
    let versions = style::width(rows.iter().map(|row| row.1).chain(["Version"]));
    writeln!(
        w,
        "{}  {}  {}",
        style::column(style::HEADING, "Package", names),
        style::column(style::HEADING, "Version", versions),
        style::paint(style::HEADING, "Pending"),
    )?;
    for (name, version, severity, pending) in &rows {
        writeln!(
            w,
            "{}  {}  {}",
            style::column(style::NAME, name, names),
            style::column(Style::new(), version, versions),
            style::paint(style::bump(*severity), pending),
        )?;
    }
    // The exit code gates on errors only, so the summary line and the JSON `pending` count show pending state.
    writeln!(w, "\n{} package(s) pending", report.pending)?;
    render_diagnostics(&report.diagnostics, None, w)
}

/// One aligned `name  from → to` row per bump.
fn render_bumps<W: io::Write>(bumps: &[callisto_model::BumpRecord], cfg: &ResolvedConfig, w: &mut W) -> io::Result<()> {
    let rows: Vec<_> = bumps
        .iter()
        .map(|bump| (bump.package.display_name(), bump.from.raw(), bump))
        .collect();
    let names = style::width(rows.iter().map(|row| row.0.as_ref()));
    let froms = style::width(rows.iter().map(|row| row.1));
    for (name, from, bump) in &rows {
        writeln!(
            w,
            "  {}  {} {} {}",
            style::column(style::NAME, name, names),
            style::column(style::DIM, from, froms),
            style::paint(style::DIM, "→"),
            style::paint(style::NEW, bump.to.raw()),
        )?;
        if let Some(key) = bump.governed_by.as_ref() {
            writeln!(
                w,
                "    {}",
                style::paint(style::DIM, attribution::attribution_line(key, cfg))
            )?;
        }
    }
    Ok(())
}

/// `cfg` is the resolved config that produced `report`: callisto prints the attribution line ("governed by ...") beneath any bump or
/// diagnostic whose default could defensibly have gone the other way, and
/// only the caller's already-resolved config has the value and provenance
/// that line needs (`callisto-graph` deliberately carries only the `ConfigKey`
/// in the report itself; see `render::attribution`).
pub fn render_version<W: io::Write>(report: &VersionReport, cfg: &ResolvedConfig, w: &mut W) -> io::Result<()> {
    if report.bumps.is_empty() {
        writeln!(w, "No version changes.")?;
    } else {
        writeln!(w, "{}\n", style::paint(style::HEADING, "Version plan"))?;
        render_bumps(&report.bumps, cfg, w)?;
    }
    render_diagnostics(&report.diagnostics, Some(cfg), w)
}

pub fn render_snapshot<W: io::Write>(report: &SnapshotReport, cfg: &ResolvedConfig, w: &mut W) -> io::Result<()> {
    writeln!(
        w,
        "{} {}\n",
        style::paint(style::HEADING, "Snapshot"),
        report.snapshot_tag
    )?;
    render_bumps(&report.bumps, cfg, w)?;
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
    writeln!(w, "{}\n", style::paint(style::HEADING, "Matrix"))?;

    if report.platform_targets.is_empty() {
        writeln!(w, "  (no platform targets declared)")?;
    }

    for (pkg, group) in &report.platform_targets {
        writeln!(w, "  {pkg} [{}]:", group.kind)?;
        for t in &group.targets {
            writeln!(
                w,
                "    {:<32} runner={:<14} cross={:<5} artifact={}",
                t.triple, t.host_runner, t.use_cross, t.artifact_name
            )?;
        }
    }

    render_diagnostics(&report.diagnostics, None, w)
}

#[cfg(test)]
mod tests;
