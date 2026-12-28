use super::*;

fn stdout(text: &str) -> GitStdout {
    GitStdout(text.to_owned())
}

#[test]
fn a_failed_command_has_no_stdout_to_read() {
    let failed = CommandOutput {
        exit_code: Some(1),
        stdout: "x\n".to_owned(),
        stderr: String::new(),
    };
    assert_eq!(GitStdout::of(failed.clone()).unwrap_err(), failed);
}

#[test]
fn a_truncated_command_has_no_stdout_to_read() {
    let truncated = CommandOutput {
        exit_code: Some(0),
        stdout: format!(
            "{}{}",
            "x".repeat(crate::runner::MAX_CAPTURED_OUTPUT_BYTES),
            crate::TRUNCATION_MARKER
        ),
        stderr: String::new(),
    };
    assert_eq!(GitStdout::of(truncated.clone()).unwrap_err(), truncated);
}

#[test]
fn a_path_keeps_its_own_whitespace() {
    assert_eq!(stdout(" sub dir /\n").path(), PathBuf::from(" sub dir /"));
    assert_eq!(stdout("abc\n\n").line(), "abc\n");
}

#[test]
fn nul_fields_are_split_on_their_terminator_only() {
    assert_eq!(stdout("a b\0\nc\0").fields().collect::<Vec<_>>(), ["a b", "\nc"]);
    assert_eq!(stdout("").fields().count(), 0);
}

#[test]
fn log_entries_group_files_under_their_commit() {
    let log = stdout("\x001\0\n\nodd\0b\0\x002\0\nc\0\x003\0");
    assert_eq!(
        log.log_entries().unwrap(),
        [
            LogEntry {
                header: "1",
                files: vec!["\nodd", "b"],
            },
            LogEntry {
                header: "2",
                files: vec!["c"],
            },
            LogEntry {
                header: "3",
                files: vec![],
            },
        ]
    );
    assert!(stdout("1\0s\0").log_entries().is_err());
}
