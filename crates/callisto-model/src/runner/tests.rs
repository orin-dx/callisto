use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;

#[test]
fn capture_retries_an_interrupted_read() {
    struct Interrupting(VecDeque<std::io::Result<&'static [u8]>>);
    impl Read for Interrupting {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.pop_front() {
                None => Ok(0),
                Some(Err(error)) => Err(error),
                Some(Ok(bytes)) => {
                    buf[..bytes.len()].copy_from_slice(bytes);
                    Ok(bytes.len())
                }
            }
        }
    }
    let reader = Interrupting(
        [
            Ok(&b"before\n"[..]),
            Err(std::io::ErrorKind::Interrupted.into()),
            Ok(&b"after\n"[..]),
        ]
        .into(),
    );
    assert_eq!(capture_stream(reader, false, &[], |_| {}).unwrap(), "before\nafter\n");
}

#[test]
fn capture_reports_a_failed_read() {
    struct Failing(bool);
    impl Read for Failing {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if std::mem::replace(&mut self.0, false) {
                buf[..3].copy_from_slice(b"ok\n");
                return Ok(3);
            }
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }
    assert!(capture_stream(Failing(true), false, &[], |_| {}).is_err());
}

#[test]
fn capture_redacts_live_lines_while_returning_raw_output() {
    let mut echoed = Vec::new();
    let raw = capture_stream(
        std::io::Cursor::new(b"first token=sekrit-123\r\nlast line"),
        true,
        &["sekrit-123".to_owned()],
        |line| echoed.push(line.to_owned()),
    )
    .unwrap();
    assert_eq!(raw, "first token=sekrit-123\r\nlast line");
    assert_eq!(echoed, ["first token=[REDACTED]", "last line"]);
}

#[cfg(unix)]
#[test]
fn run_command_bounded_streams_stdin_and_echoes_redacted_stderr() {
    let echoed = Arc::new(Mutex::new(Vec::new()));
    let echoed_cb = Arc::clone(&echoed);
    let out = run_command_bounded(
        "sh",
        &["-c", "cat; echo 'err=secret-val' >&2"],
        Path::new("."),
        RunOptions {
            timeout: Some(Duration::from_secs(5)),
            stdin: Some(b"hello-stdin"),
            echo: LiveEcho::STDERR,
            live_secrets: vec!["secret-val".to_owned()],
            child_env: ChildEnvironment::default(),
        },
        move |line| echoed_cb.lock().unwrap().push(line.to_owned()),
    )
    .unwrap();
    assert!(out.success());
    assert_eq!(out.stdout, "hello-stdin");
    assert_eq!(out.stderr, "err=secret-val\n");
    assert_eq!(echoed.lock().unwrap().as_slice(), ["err=[REDACTED]"]);
}

#[cfg(unix)]
#[test]
fn run_command_bounded_without_timeout_caps_chatty_output() {
    let over_cap = MAX_CAPTURED_OUTPUT_BYTES + 262_144;
    let out = run_command_bounded(
        "sh",
        &["-c", &format!("head -c {over_cap} /dev/zero")],
        Path::new("."),
        RunOptions {
            timeout: None,
            stdin: None,
            echo: LiveEcho::NONE,
            live_secrets: Vec::new(),
            child_env: ChildEnvironment::default(),
        },
        |_| {},
    )
    .unwrap();
    assert!(out.success());
    assert!(out.stdout.len() < over_cap);
    assert!(out.stdout.contains("[output truncated]"));
}

#[cfg(unix)]
#[test]
fn cargo_publisher_child_receives_only_explicit_target_token() {
    const CHILD: &str = "CALLISTO_TEST_CARGO_SCOPED_TOKEN_CHILD";

    if std::env::var_os(CHILD).is_some() {
        let dir = tempfile::tempdir().unwrap();
        let cargo = dir.path().join("cargo");
        std::fs::write(&cargo, "#!/bin/sh\nexec /usr/bin/env\n").unwrap();
        std::fs::set_permissions(&cargo, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

        let out = run_command_bounded(
            cargo.to_str().unwrap(),
            &[],
            Path::new("."),
            RunOptions {
                timeout: Some(Duration::from_secs(5)),
                stdin: None,
                echo: LiveEcho::NONE,
                live_secrets: Vec::new(),
                child_env: ChildEnvironment {
                    remove: CredentialPolicy::ACTION_SECRET_INPUTS,
                    set: &[("CARGO_REGISTRIES_TARGET_TOKEN", "target-secret")],
                },
            },
            |_| {},
        )
        .unwrap();
        assert!(out.success());
        assert!(out.stdout.contains("CARGO_REGISTRIES_TARGET_TOKEN=target-secret"));
        assert!(!out.stdout.contains("CARGO_REGISTRIES_OTHER_TOKEN"));
        assert!(!out.stdout.contains("cargo_registries_lower_token"));
        assert!(!out.stdout.contains("CARGO_REGISTRY_TOKEN="));
        return;
    }

    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::cargo_publisher_child_receives_only_explicit_target_token")
        .env(CHILD, "1")
        .env("CARGO_REGISTRY_TOKEN", "default-secret")
        .env("CARGO_REGISTRIES_TARGET_TOKEN", "target-secret")
        .env("CARGO_REGISTRIES_OTHER_TOKEN", "other-secret")
        .env("cargo_registries_lower_token", "lower-secret")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "nested child test failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
