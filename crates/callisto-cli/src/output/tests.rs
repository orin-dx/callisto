use callisto_model::{Diagnostic, Report};
use serde::Deserialize;

use super::*;

#[derive(Serialize, Deserialize)]
struct FakeReport {
    value: u32,
}

impl callisto_model::Report for FakeReport {
    const COMMAND: &'static str = "fake-report";

    fn schema_version(&self) -> u32 {
        1
    }

    fn diagnostics(&self) -> &[Diagnostic] {
        &[]
    }
}

#[test]
fn emit_report_injects_command_schema_version_and_dry_run() {
    let mut buf = Vec::new();
    emit_report(&mut buf, &FakeReport { value: 7 }, false).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"command": "fake-report", "schemaVersion": 1, "dryRun": false, "value": 7})
    );
}

/// The payload's own `schemaVersion` field must not survive alongside the
/// envelope's -- exactly one `"schemaVersion"` key, not two.
#[test]
fn emit_report_does_not_duplicate_schema_version_key() {
    let mut buf = Vec::new();
    emit_report(&mut buf, &FakeReport { value: 1 }, true).unwrap();
    let text = String::from_utf8(buf).unwrap();
    assert_eq!(text.matches("\"schemaVersion\"").count(), 1, "got:\n{text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["dryRun"], true, "got:\n{text}");
}

/// Against a real closed pipe the raw write fails with `BrokenPipe` (so the test reproduces the condition), and
/// [`Stdout`] counts the write as done.
#[cfg(unix)]
#[test]
fn stdout_counts_a_write_to_a_closed_pipe_as_done() {
    use std::os::unix::net::UnixStream;

    let (mut writer, reader) = UnixStream::pair().expect("create socket pair");
    drop(reader);

    // The peer's close is not always visible to the very first write, so keep writing until it surfaces.
    let raw_err = (0..64)
        .find_map(|_| writer.write_all(&[0u8; 4096]).err())
        .expect("writing to a closed UnixStream peer must fail");
    assert_eq!(raw_err.kind(), io::ErrorKind::BrokenPipe, "{raw_err:?}");

    let mut sink = Stdout::new(writer);
    let result = sink
        .write_all(b"more data after the pipe broke")
        .and_then(|()| sink.flush());
    assert!(result.is_ok(), "{result:?}");
}

/// Only the closed pipe is quiet: any other error reaches the caller.
#[test]
fn stdout_returns_other_errors() {
    struct AlwaysFails;
    impl Write for AlwaysFails {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "nope"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let result = Stdout::new(AlwaysFails).write_all(b"data");
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn report_trait_accessors_expose_schema_version_and_diagnostics() {
    let report = FakeReport { value: 1 };
    assert_eq!(report.schema_version(), 1);
    assert!(report.diagnostics().is_empty());
}

/// `log_line` routes purely by `OutputFormat` (Json -> stderr, Text ->
/// stdout); it writes directly to the process's real fds rather than a
/// caller-supplied writer, so its destination isn't capturable in-process.
/// This exercises both branches to prove neither panics.
#[test]
fn log_line_does_not_panic_for_either_output_format() {
    log_line(OutputFormat::Json, "to stderr").unwrap();
    log_line(OutputFormat::Text, "to stdout").unwrap();
}

#[test]
fn json_is_indented_only_for_a_terminal() {
    let value = serde_json::json!({"a": 1});
    assert_eq!(super::json_text(&value, false), r#"{"a":1}"#);
    assert_eq!(super::json_text(&value, true), "{\n  \"a\": 1\n}");
}
