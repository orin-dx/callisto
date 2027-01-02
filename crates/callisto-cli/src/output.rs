use std::io::{self, Write};

use serde::Serialize;

use crate::cli::OutputFormat;

/// What a command prints on stdout with `--format json`: the report's fields plus `schemaVersion`, `command` and
/// `dryRun`.
// The shared keys come last so they replace any the report flattened in; `schema --type` derives from this type.
#[derive(Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(transform = dedup_required)]
pub(crate) struct Envelope<R> {
    #[serde(flatten)]
    pub report: R,
    pub schema_version: u32,
    pub command: &'static str,
    pub dry_run: bool,
}

// A report with its own `schemaVersion` would list it twice in `required`, which JSON Schema forbids.
fn dedup_required(schema: &mut schemars::Schema) {
    if let Some(serde_json::Value::Array(required)) = schema.get_mut("required") {
        let mut seen = std::collections::HashSet::new();
        required.retain(|key| seen.insert(key.to_string()));
    }
}

/// Serializes any `Report` value to the `Envelope` every command shares. `command` comes from `R::COMMAND`,
/// `schemaVersion` from `Report::schema_version()`. Callers pass their `Report` here instead of building JSON.
pub fn emit_report<W: io::Write, R: callisto_model::Report>(w: &mut W, val: &R, dry_run: bool) -> io::Result<()> {
    // Through a map, so a key the report flattened in appears once, holding the envelope's value.
    let value = serde_json::to_value(Envelope {
        report: val,
        schema_version: val.schema_version(),
        command: R::COMMAND,
        dry_run,
    })?;
    writeln!(w, "{}", json_text(&value, stdout_is_terminal()))
}

/// JSON as a stream should carry it: indented for someone at a terminal, one line for a program reading it.
pub fn json_text(value: &serde_json::Value, terminal: bool) -> String {
    if terminal {
        format!("{value:#}")
    } else {
        value.to_string()
    }
}

/// Whether someone is reading stdout at a terminal.
#[expect(clippy::disallowed_methods, reason = "only asks whether stdout is a terminal")]
fn stdout_is_terminal() -> bool {
    io::IsTerminal::is_terminal(&io::stdout())
}

/// Standard output as every command writes it. A reader that closes it early (`callisto status | head`) ends the
/// output, not the command: a write to the closed pipe counts as done. Any other write error is returned.
pub struct Stdout<W>(W);

impl<W: Write> Stdout<W> {
    pub fn new(inner: W) -> Self {
        Self(inner)
    }
}

/// The process's stdout, through [`Stdout`].
#[expect(clippy::disallowed_methods, reason = "the one place stdout is opened for writing")]
pub fn stdout() -> Stdout<io::Stdout> {
    Stdout::new(io::stdout())
}

impl<W: Write> Write for Stdout<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.0.write(buf) {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(buf.len()),
            result => result,
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.0.flush() {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            result => result,
        }
    }
}

/// Writes `bytes` to [`stdout`].
pub fn write_stdout(bytes: &[u8]) -> io::Result<()> {
    stdout().write_all(bytes)
}

/// Writes one line (plus trailing newline) through [`write_stdout`].
pub fn emit_line(line: &str) -> io::Result<()> {
    write_stdout(format!("{line}\n").as_bytes())
}

pub use callisto_graph::note::advise;

/// Writes one line of wizard narration (`callisto add`'s step prompts) to stderr, off stdout so a script piping
/// stdout never sees prompt text mixed into a report or changeset preview.
pub fn prompt_line(line: &str) -> io::Result<()> {
    writeln!(io::stderr(), "{line}")
}

/// A progress line: stdout in text; in JSON, where stdout carries only the report, an advisory line on stderr.
pub fn log_line(format: OutputFormat, line: &str) -> io::Result<()> {
    match format {
        OutputFormat::Json => {
            advise(&mut io::stderr(), format_args!("{line}\n"));
            Ok(())
        }
        OutputFormat::Text => emit_line(line),
    }
}

#[cfg(test)]
mod tests;
