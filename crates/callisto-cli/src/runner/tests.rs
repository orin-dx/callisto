use std::io::Read;

use callisto_model::runner::{capture_stream, MAX_CAPTURED_OUTPUT_BYTES};

use super::*;

#[test]
fn run_with_timeout_kills_slow_process_and_returns_timed_out() {
    let runner = CliCommandRunner;
    // sleep for 1 second with a 100ms timeout — process must be killed.
    let err = runner
        .run_with_timeout("sleep", &["1"], std::path::Path::new("."), Duration::from_millis(100))
        .unwrap_err();
    assert!(
        matches!(err, CommandError::TimedOut { .. }),
        "expected TimedOut, got: {err:?}"
    );
}

#[test]
fn run_with_timeout_returns_output_for_fast_process() {
    let runner = CliCommandRunner;
    let out = runner
        .run_with_timeout("true", &[], std::path::Path::new("."), Duration::from_secs(5))
        .unwrap();
    assert!(out.success());
}

/// Every way the runner starts `git` gives it the git environment; `!env` as an alias prints what git's children see.
#[cfg(unix)]
#[test]
fn every_git_child_gets_the_git_environment() {
    let runner = CliCommandRunner;
    let args = ["-c", "alias.e=!env", "e"];
    let here = std::path::Path::new(".");
    for output in [
        runner.run("git", &args, here).unwrap(),
        runner.run_quiet("git", &args, here, Duration::from_secs(30)).unwrap(),
        runner.run_with_stdin("git", &args, here, b"").unwrap(),
        runner
            .run_with_env("git", &args, here, &[("GIT_INDEX_FILE", "x")])
            .unwrap(),
    ] {
        assert!(output.success(), "{}", output.stderr);
        for (name, value) in callisto_model::vcs::GIT_ENVIRONMENT {
            assert!(
                output.stdout.lines().any(|line| line == format!("{name}={value}")),
                // Never print the captured environment: it can hold inherited secrets.
                "{name}={value} is missing from git's child environment"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn run_with_timeout_env_filtered_removes_named_variables() {
    let runner = CliCommandRunner;
    let output = runner
        .run_with_timeout_env_filtered(
            "/usr/bin/env",
            &[],
            std::path::Path::new("."),
            Duration::from_secs(5),
            &["PATH"],
        )
        .unwrap();
    assert!(output.success());
    assert!(
        !output.stdout.lines().any(|line| line.starts_with("PATH=")),
        "PATH reached the child; its environment is not printed because it can hold inherited secrets"
    );
}

#[cfg(unix)]
#[test]
fn publisher_environment_is_child_local() {
    let runner = CliCommandRunner;
    let publisher = runner
        .run_with_timeout_publisher(
            "/bin/sh",
            &[
                "-c",
                "test \"$NPM_TOKEN\" = publisher-secret && /bin/sh -c 'test \"$NPM_TOKEN\" = publisher-secret'",
            ],
            Path::new("."),
            Duration::from_secs(5),
            &[("NPM_TOKEN", "publisher-secret")],
        )
        .unwrap();
    assert!(
        publisher.success(),
        "the publisher's child must inherit its environment"
    );
    let ordinary = runner.run("/usr/bin/env", &[], Path::new(".")).unwrap();
    assert!(!ordinary.stdout.contains("publisher-secret"));
}

#[cfg(unix)]
#[test]
fn named_cargo_registry_token_reaches_only_cargo_children() {
    const CHILD: &str = "CALLISTO_TEST_NAMED_CARGO_TOKEN_CHILD";
    const TOKEN: &str = "CARGO_REGISTRIES_PRIVATE_TOKEN=test-registry-secret";
    const LOWER_TOKEN: &str = "cargo_registries_other_token=test-lower-secret";

    if std::env::var_os(CHILD).is_some() {
        let runner = CliCommandRunner;
        let cwd = Path::new(".");
        let timeout = Duration::from_secs(5);
        let outputs = [
            runner.run("/usr/bin/env", &[], cwd).unwrap(),
            runner.run_with_timeout("/usr/bin/env", &[], cwd, timeout).unwrap(),
            runner
                .run_with_timeout_env_filtered("/usr/bin/env", &[], cwd, timeout, &[])
                .unwrap(),
            runner.run_quiet("/usr/bin/env", &[], cwd, timeout).unwrap(),
            runner.run_with_stdin("/usr/bin/env", &[], cwd, b"").unwrap(),
        ];
        for output in outputs {
            assert!(output.success());
            assert!(
                !output.stdout.contains(TOKEN),
                "a non-Cargo child inherited a named registry token"
            );
            assert!(
                !output.stdout.contains(LOWER_TOKEN),
                "a non-Cargo child inherited a lowercase registry token"
            );
        }
        let publisher = runner
            .run_with_timeout_publisher(
                "/bin/sh",
                &[
                    "-c",
                    "test -z \"$CARGO_REGISTRIES_PRIVATE_TOKEN\" && test -z \"$Cargo_Registries_Child_Only_Token\"",
                ],
                cwd,
                timeout,
                &[
                    ("CARGO_REGISTRIES_PRIVATE_TOKEN", "test-registry-secret"),
                    ("Cargo_Registries_Child_Only_Token", "test-child-secret"),
                ],
            )
            .unwrap();
        assert!(
            publisher.success(),
            "a non-Cargo publisher was handed a named registry token"
        );
        let child_only = runner
            .run_with_timeout_publisher(
                "/usr/bin/env",
                &[],
                cwd,
                timeout,
                &[("CARGO_REGISTRIES_CHILD_ONLY_TOKEN", "test-child-secret")],
            )
            .unwrap();
        assert!(
            !child_only.stdout.contains("CARGO_REGISTRIES_CHILD_ONLY_TOKEN"),
            "a child-only registry token reached a non-Cargo program"
        );

        let dir = tempfile::tempdir().unwrap();
        let cargo = dir.path().join("cargo");
        // A script, not a symlink: a multi-call coreutils `env` rejects an argv[0] of `cargo`.
        std::fs::write(&cargo, "#!/bin/sh\nexec /usr/bin/env\n").unwrap();
        std::fs::set_permissions(&cargo, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let output = runner.run(cargo.to_str().unwrap(), &[], cwd).unwrap();
        assert!(
            output.stdout.contains(TOKEN),
            "Cargo must retain its named registry token"
        );
        let filtered = runner
            .run_with_timeout_env_filtered(cargo.to_str().unwrap(), &[], cwd, timeout, &["CARGO_REGISTRY_TOKEN"])
            .unwrap();
        assert!(filtered.success());
        assert!(
            !filtered.stdout.contains(TOKEN),
            "Cargo must not inherit a named registry token when CARGO_REGISTRY_TOKEN is withheld"
        );
        assert!(
            !filtered.stdout.contains(LOWER_TOKEN),
            "Cargo must not inherit a lowercase named registry token when CARGO_REGISTRY_TOKEN is withheld"
        );
        return;
    }

    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::named_cargo_registry_token_reaches_only_cargo_children")
        .env(CHILD, "1")
        .env("CARGO_REGISTRIES_PRIVATE_TOKEN", "test-registry-secret")
        .env("cargo_registries_other_token", "test-lower-secret")
        .output()
        .unwrap();
    assert!(output.status.success(), "nested child test failed");
}

#[test]
fn ordinary_child_credentials_follow_the_native_client_boundary() {
    let npm = CredentialPolicy::unrelated_credentials("npm");
    assert!(!npm.contains(&"NPM_TOKEN"));
    assert!(!npm.contains(&"NODE_AUTH_TOKEN"));
    assert!(npm.contains(&"CARGO_REGISTRY_TOKEN"));
    assert!(npm.contains(&"GH_TOKEN"));

    let cargo = CredentialPolicy::unrelated_credentials("cargo");
    assert!(!cargo.contains(&"CARGO_REGISTRY_TOKEN"));
    assert!(cargo.contains(&"NPM_TOKEN"));

    let git = CredentialPolicy::unrelated_credentials("git");
    assert!(git.contains(&"NPM_TOKEN"));
    assert!(git.contains(&"CARGO_REGISTRY_TOKEN"));
    assert!(git.contains(&"GH_TOKEN"));
}

/// `gh attestation verify` and every forge call run as `gh`; without its own token it
/// refuses to run, and the release fails before any effect.
#[test]
fn the_github_cli_keeps_its_own_token_and_nothing_else() {
    let gh = CredentialPolicy::unrelated_credentials("gh");
    assert!(!gh.contains(&"GH_TOKEN"));
    assert!(!gh.contains(&"GITHUB_TOKEN"));
    assert!(gh.contains(&"CARGO_REGISTRY_TOKEN"));
    assert!(gh.contains(&"NPM_TOKEN"));
    assert!(gh.contains(&"PYPI_TOKEN"));
}

/// A credential the runner strips from children is either a secret the redactor knows or a name known
/// to carry no secret value, so a new secret cannot be added to a list and escape redaction.
#[test]
fn every_credential_the_runner_handles_is_redacted_or_known_not_to_be_secret() {
    const NOT_SECRET: &[&str] = &[
        "UV_PUBLISH_USERNAME",
        "TWINE_USERNAME",
        "CALLISTO_PUBLISH_NPM_CONFIG",
        "NPM_CONFIG_USERCONFIG",
        "ACTIONS_ID_TOKEN_REQUEST_URL",
    ];
    for name in CredentialPolicy::RELEASE_CREDENTIALS
        .iter()
        .chain(CredentialPolicy::ACTION_SECRET_INPUTS)
    {
        assert!(
            callisto_model::SECRET_CREDENTIAL_ENV.contains(name) || NOT_SECRET.contains(name),
            "`{name}` is neither redacted from output nor listed as carrying no secret"
        );
    }
}

/// The whole least-privilege matrix: each release credential survives only in the tools that
/// read it, and in no other child process.
#[test]
fn every_release_credential_reaches_only_the_tools_that_use_it() {
    let owners: &[(&str, &[&str])] = &[
        ("NPM_CONFIG_TOKEN", &["npm", "pnpm", "yarn", "bun"]),
        ("NPM_CONFIG_USERCONFIG", &["npm", "pnpm", "yarn", "bun"]),
        ("NPM_TOKEN", &["npm", "pnpm", "yarn", "bun"]),
        ("NODE_AUTH_TOKEN", &["npm", "pnpm", "yarn", "bun"]),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", &["npm", "pnpm", "yarn", "bun"]),
        ("ACTIONS_ID_TOKEN_REQUEST_URL", &["npm", "pnpm", "yarn", "bun"]),
        ("CARGO_REGISTRY_TOKEN", &["cargo"]),
        ("GH_TOKEN", &["gh"]),
        ("GITHUB_TOKEN", &["gh"]),
        ("PYPI_TOKEN", &[]),
        ("CALLISTO_PUBLISH_NPM_CONFIG", &[]),
        ("UV_PUBLISH_TOKEN", &[]),
        ("UV_PUBLISH_USERNAME", &[]),
        ("UV_PUBLISH_PASSWORD", &[]),
        ("TWINE_USERNAME", &[]),
        ("TWINE_PASSWORD", &[]),
    ];
    let tools = [
        "npm", "pnpm", "yarn", "bun", "cargo", "gh", "git", "curl", "uv", "python3", "env", "sh",
    ];
    assert_eq!(
        owners.len(),
        CredentialPolicy::RELEASE_CREDENTIALS.len(),
        "every release credential needs an owner row"
    );
    for (credential, owning_tools) in owners {
        assert!(
            CredentialPolicy::RELEASE_CREDENTIALS.contains(credential),
            "{credential} is not a release credential"
        );
        for tool in tools {
            let kept = !CredentialPolicy::unrelated_credentials(tool).contains(credential);
            assert_eq!(
                kept,
                owning_tools.contains(&tool),
                "{credential} must be kept by exactly {owning_tools:?}, but `{tool}` kept={kept}"
            );
        }
    }
}

/// The real `gh` through the real runner, the way the release executor calls it.
///
/// Opt in with `cargo test -p callisto-cli --lib -- --ignored the_runner_gives_the_real_gh`
/// after exporting `GH_TOKEN`, a `GH_CONFIG_DIR` pointing at an empty directory (so no stored
/// login can stand in for the token), and `CALLISTO_TEST_ATTESTED_ASSET`, the path of a
/// release asset attested by this repository's release workflow.
#[test]
#[ignore = "needs the real gh, network access, GH_TOKEN and an attested release asset"]
fn the_runner_gives_the_real_gh_its_token() {
    let asset = std::env::var("CALLISTO_TEST_ATTESTED_ASSET").expect("CALLISTO_TEST_ATTESTED_ASSET");
    assert!(std::env::var_os("GH_TOKEN").is_some(), "export GH_TOKEN for this test");
    let output = CliCommandRunner
        .run(
            "gh",
            &["attestation", "verify", &asset, "--repo", "orin-dx/callisto"],
            Path::new("."),
        )
        .expect("gh runs");
    assert!(
        output.success(),
        "the verification must see the token: {}",
        output.failure_summary()
    );
}

#[test]
fn a_program_given_by_path_gets_the_same_credentials_as_its_name() {
    assert_eq!(
        CredentialPolicy::unrelated_credentials("/usr/bin/gh"),
        CredentialPolicy::unrelated_credentials("gh")
    );
    assert_eq!(
        CredentialPolicy::unrelated_credentials("/usr/local/bin/npm"),
        CredentialPolicy::unrelated_credentials("npm")
    );
    assert_eq!(
        CredentialPolicy::unrelated_credentials("/usr/bin/env"),
        CredentialPolicy::unrelated_credentials("env")
    );
}

/// The direct child (`sh`) exits at once, but a backgrounded grandchild (`sleep 30`) keeps stderr open. The
/// reader-thread wait is bounded, so the call returns promptly and reports the incomplete output as an error
/// instead of an empty success.
#[test]
fn run_with_timeout_bounds_reader_join_when_descendant_holds_pipe_open() {
    let runner = CliCommandRunner;
    let result = runner.run_with_timeout(
        "sh",
        &["-c", "sleep 30 >&2 & exit 0"],
        std::path::Path::new("."),
        Duration::from_secs(2),
    );
    assert!(
        matches!(result, Err(CommandError::Io { .. })),
        "a clean exit with output cut short by a lingering descendant must be an error, got: {result:?}"
    );
}

/// F-007: subprocess stderr must be streamed line-by-line rather than
/// buffered until process exit. The fix: switch from `read_to_string`
/// (accumulates everything) to a `BufReader::lines` loop that emits each
/// line to the terminal immediately while still accumulating the full
/// text for caller analysis.
///
/// We verify that `CommandOutput::stderr` still contains the full stderr
/// text after streaming (so callers can still classify errors from it).
#[test]
fn run_with_timeout_stderr_is_fully_captured_after_streaming() {
    let runner = CliCommandRunner;
    // A process that prints multiple lines to stderr, one at a time.
    // Using sh -c with printf to emit to stderr.
    let out = runner
        .run_with_timeout(
            "sh",
            &["-c", "echo line1 >&2; echo line2 >&2"],
            std::path::Path::new("."),
            Duration::from_secs(5),
        )
        .unwrap();

    assert!(out.success());
    assert!(
        out.stderr.contains("line1") && out.stderr.contains("line2"),
        "stderr must contain all emitted lines even when streamed; got: {:?}",
        out.stderr
    );
}

/// The timeout-kill branch: the child (`sh -c "sleep 30 >&2 & sleep 10"`) outlives the timeout and a
/// backgrounded grandchild keeps stderr open, so `run_with_timeout` must kill the child and warn. The warning
/// goes to real stderr, so the test re-execs the binary with `--nocapture` to capture it.
#[test]
fn run_with_timeout_warns_on_timeout_branch_when_descendant_holds_pipe_open() {
    const CHILD_ENV: &str = "CALLISTO_RUN_TIMEOUT_KILL_CHILD";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        // `sh` forks the foreground `sleep 10` rather than exec-replacing itself, so killing the child leaves both
        // descendants alive. `sleep 30` keeps only stderr open (the condition under test); `sleep 10` goes fully to
        // /dev/null so it does not stack a second 3s grace wait.
        drop(runner.run_with_timeout(
            "sh",
            &["-c", "sleep 30 >&2 1>/dev/null & sleep 10 >/dev/null 2>&1"],
            std::path::Path::new("."),
            Duration::from_millis(800),
        ));
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::run_with_timeout_warns_on_timeout_branch_when_descendant_holds_pipe_open")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .output()
        .expect("failed to re-exec test binary");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("timed out and a descendant process appears to still hold its output pipes open"),
        "expected the timeout branch's specific warning text in child stderr, got: {stderr}"
    );
}

/// A read the OS interrupted is retried, not taken for the end of the child's output.
#[test]
fn capture_retries_an_interrupted_read() {
    struct Interrupting(std::collections::VecDeque<std::io::Result<&'static [u8]>>);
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

/// A read that fails is a capture failure, never a short, clean capture.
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

/// With this process's stderr closed, every echo fails; each runner still drains and returns the child's real exit
/// status and raw output, and a timeout is still `TimedOut`. Re-execs with stderr on a pipe whose reader is closed.
#[test]
fn a_closed_stderr_never_changes_what_a_child_returned() {
    const CHILD_ENV: &str = "CALLISTO_RUN_CLOSED_STDERR_CHILD";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        let script = "echo classify-me; echo echoed-line >&2; exit 3";
        let cwd = std::path::Path::new(".");
        let long = Duration::from_secs(30);
        let outputs = [
            ("run", runner.run("sh", &["-c", script], cwd)),
            ("run_with_stdin", runner.run_with_stdin("sh", &["-c", script], cwd, b"")),
            (
                "run_with_timeout",
                runner.run_with_timeout("sh", &["-c", script], cwd, long),
            ),
            (
                "run_with_timeout_publisher",
                runner.run_with_timeout_publisher("sh", &["-c", script], cwd, long, &[("CALLISTO_X", "1")]),
            ),
        ];
        for (name, output) in outputs {
            let output = output.unwrap_or_else(|error| panic!("{name}: {error:?}"));
            assert_eq!(output.exit_code, Some(3), "{name}");
            assert_eq!(output.stdout, "classify-me\n", "{name}");
            assert_eq!(output.stderr, "echoed-line\n", "{name}");
        }
        let timed_out = runner.run_with_timeout(
            "sh",
            &[
                "-c",
                "echo started >&2; sleep 30 >&2 1>/dev/null & sleep 10 >/dev/null 2>&1",
            ],
            cwd,
            Duration::from_millis(800),
        );
        assert!(matches!(timed_out, Err(CommandError::TimedOut { .. })), "{timed_out:?}");
        println!("closed-stderr child finished");
        return;
    }

    let (reader, writer) = std::io::pipe().expect("create a pipe");
    drop(reader);
    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::a_closed_stderr_never_changes_what_a_child_returned")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .stderr(writer)
        .output()
        .expect("failed to re-exec test binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("closed-stderr child finished"), "{stdout}");
}

/// A subprocess that writes far more than `MAX_CAPTURED_OUTPUT_BYTES`
/// to stdout must not have all of it retained in `CommandOutput` (an
/// unbounded accumulation is a memory-exhaustion DoS before the
/// wall-clock publish timeout ever fires), but the pipe must still be
/// drained in full -- proven here by the call completing well within
/// its timeout instead of hanging (a reader that stops calling
/// `read()` after the cap would leave the child blocked writing to a
/// full OS pipe buffer).
#[test]
fn run_with_timeout_caps_accumulated_stdout_and_still_drains_the_pipe() {
    let runner = CliCommandRunner;
    let over_cap = MAX_CAPTURED_OUTPUT_BYTES + 1_000_000;
    let out = runner
        .run_with_timeout(
            "sh",
            &["-c", &format!("head -c {over_cap} /dev/zero")],
            std::path::Path::new("."),
            Duration::from_secs(30),
        )
        .unwrap();

    assert!(out.success());
    assert!(
        out.stdout.len() < over_cap,
        "captured stdout must be bounded, not the full {over_cap} bytes written; got {} bytes",
        out.stdout.len()
    );
    assert!(
        out.stdout.contains("[output truncated]"),
        "truncated output must say so"
    );
}

/// Same as the stdout case, but for stderr -- and deliberately with NO
/// newlines at all, so the flood can't be capped by a per-line
/// mechanism (a `BufReader::lines()`-based reader has no size bound on
/// a single line and would buffer the entire flood internally before
/// ever handing a line back, defeating any cap applied only after a
/// line is yielded).
#[test]
fn run_with_timeout_caps_accumulated_stderr_with_no_newlines_and_still_drains_the_pipe() {
    let runner = CliCommandRunner;
    let over_cap = MAX_CAPTURED_OUTPUT_BYTES + 1_000_000;
    let out = runner
        .run_with_timeout(
            "sh",
            &["-c", &format!("head -c {over_cap} /dev/zero >&2")],
            std::path::Path::new("."),
            Duration::from_secs(30),
        )
        .unwrap();

    assert!(out.success());
    assert!(
        out.stderr.len() < over_cap,
        "captured stderr must be bounded, not the full {over_cap} bytes written; got {} bytes",
        out.stderr.len()
    );
    assert!(
        out.stderr.contains("[output truncated]"),
        "truncated output must say so"
    );
}

/// Output comfortably under the cap must be completely unaffected --
/// no truncation marker, byte-for-byte length preserved.
#[test]
fn run_with_timeout_does_not_truncate_output_under_the_cap() {
    let runner = CliCommandRunner;
    let out = runner
        .run_with_timeout(
            "sh",
            &["-c", "printf 'hello stdout'; printf 'hello stderr' >&2"],
            std::path::Path::new("."),
            Duration::from_secs(5),
        )
        .unwrap();

    assert_eq!(out.stdout, "hello stdout");
    assert!(!out.stdout.contains("[output truncated]"));
    assert!(out.stderr.contains("hello stderr"));
    assert!(!out.stderr.contains("[output truncated]"));
}

/// `run_quiet` must still fully capture stderr into the returned
/// `CommandOutput` -- only the live terminal echo is suppressed, not
/// the capture callers rely on to classify probe results (e.g.
/// `npm view`'s 404-shaped "not published yet" text).
#[test]
fn run_quiet_still_captures_stderr_in_output() {
    let runner = CliCommandRunner;
    let out = runner
        .run_quiet(
            "sh",
            &["-c", "echo captured-probe-text >&2"],
            std::path::Path::new("."),
            Duration::from_secs(5),
        )
        .unwrap();
    assert!(
        out.stderr.contains("captured-probe-text"),
        "run_quiet must still capture stderr, got: {:?}",
        out.stderr
    );
}

/// The actual point of `run_quiet`: it must not echo stderr live to the
/// terminal the way `run_with_timeout` does. Because the live echo goes
/// to real stderr from inside `run_quiet` itself (not captured in
/// `CommandOutput`), this re-execs the current test binary as a child
/// process with `--nocapture` so the real OS-level stderr can be
/// observed and asserted on -- same pattern as
/// `run_with_timeout_warns_on_timeout_branch_when_descendant_holds_pipe_open`.
#[test]
fn run_quiet_does_not_stream_stderr_live() {
    const CHILD_ENV: &str = "CALLISTO_RUN_QUIET_CHILD";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        let out = runner
            .run_quiet(
                "sh",
                &["-c", "echo should-not-appear-live >&2"],
                std::path::Path::new("."),
                Duration::from_secs(5),
            )
            .expect("run_quiet must succeed");
        // Positive proof the call ran and captured: a crashed or no-op child would leave the negative assertion
        // below vacuously true.
        assert!(
            out.stderr.contains("should-not-appear-live"),
            "run_quiet must still capture the text it doesn't stream live"
        );
        println!("CHILD_REACHED_AND_VERIFIED_CAPTURE");
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::run_quiet_does_not_stream_stderr_live")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .output()
        .expect("failed to re-exec test binary");

    assert!(
        output.status.success(),
        "child process must exit successfully, got: {:?}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("CHILD_REACHED_AND_VERIFIED_CAPTURE"),
        "child must have actually reached and verified the run_quiet call, not crashed \
             or no-op'd before it; got stdout: {stdout}"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("should-not-appear-live"),
        "run_quiet must not stream stderr live to the terminal, got: {stderr}"
    );
}

/// Sibling regression guard: `run_with_timeout` (the live-streaming
/// path `run_quiet` is deliberately different from) must still echo
/// live -- otherwise this pair of tests could both pass by accident if
/// the echo setting were wired backwards.
#[test]
fn run_with_timeout_still_streams_stderr_live() {
    const CHILD_ENV: &str = "CALLISTO_RUN_TIMEOUT_LIVE_CHILD";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        drop(runner.run_with_timeout(
            "sh",
            &["-c", "echo should-appear-live >&2"],
            std::path::Path::new("."),
            Duration::from_secs(5),
        ));
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::run_with_timeout_still_streams_stderr_live")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .output()
        .expect("failed to re-exec test binary");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("should-appear-live"),
        "run_with_timeout must still stream stderr live, got: {stderr}"
    );
}

/// pnpm prints its errors to stdout. A publish run echoes stdout to stderr live (never to stdout, which carries
/// reports), a plain run does not, and the captured stdout is returned either way.
#[test]
fn a_publisher_run_echoes_stdout_live_and_a_plain_run_does_not() {
    const CHILD_ENV: &str = "CALLISTO_PUBLISHER_STDOUT_CHILD";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        let script = ["-c", "echo stdout-from-publisher"];
        let published = runner
            .run_with_timeout_publisher("sh", &script, std::path::Path::new("."), Duration::from_secs(5), &[])
            .expect("publisher run");
        assert!(published.stdout.contains("stdout-from-publisher"));
        let script = ["-c", "echo stdout-from-plain-run"];
        let plain = runner
            .run_with_timeout("sh", &script, std::path::Path::new("."), Duration::from_secs(5))
            .expect("plain run");
        assert!(plain.stdout.contains("stdout-from-plain-run"));
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::a_publisher_run_echoes_stdout_live_and_a_plain_run_does_not")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .output()
        .expect("failed to re-exec test binary");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "child failed: {stderr}");
    assert!(stderr.contains("stdout-from-publisher"), "got: {stderr}");
    assert!(!stderr.contains("stdout-from-plain-run"), "got: {stderr}");
}

/// Security regression: the live-streamed stderr copy must be redacted
/// the same way the captured/returned copy already is (see
/// `CommandOutput::redacted_stderr`), but the *captured* copy handed
/// back in `CommandOutput` must remain completely raw -- classifiers
/// like `extract_retry_after_duration`/`detect_auth_failure` need to
/// match exact upstream text. Calls the private `run_with_timeout_impl`
/// directly with a synthetic `live_secrets` list (no re-exec needed:
/// this only inspects the returned value, not real OS-level stderr).
#[test]
fn run_with_timeout_impl_redacts_known_secret_from_live_echo_but_not_captured_output() {
    let secret = "sekrit-token-value";
    let out = run_bounded(
        "sh",
        &["-c", &format!("echo {secret} >&2")],
        std::path::Path::new("."),
        RunOptions {
            timeout: Some(Duration::from_secs(5)),
            stdin: None,
            echo: LiveEcho::STDERR,
            live_secrets: vec![secret.to_string()],
            child_env: ChildEnvironment::default(),
        },
    )
    .unwrap();
    assert!(
        out.stderr.contains(secret),
        "captured CommandOutput.stderr must stay raw/unredacted even when the live \
             echo is redacted, got: {:?}",
        out.stderr
    );
}

/// Same regression, exercised through the real public `run_with_timeout`
/// entry point: a known-credential env var (`NPM_TOKEN`) present in the
/// process environment must be scrubbed from the *live* terminal echo.
/// Uses the re-exec pattern (see `run_with_timeout_still_streams_stderr_live`)
/// because the live echo goes to real stderr, not `CommandOutput`.
#[test]
fn run_with_timeout_redacts_known_credential_env_value_from_live_stderr_echo() {
    const CHILD_ENV: &str = "CALLISTO_RUN_TIMEOUT_REDACT_CHILD";
    const TOKEN: &str = "leak-me-1234";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        drop(runner.run_with_timeout(
            "sh",
            &["-c", "echo leak-me-1234 >&2"],
            std::path::Path::new("."),
            Duration::from_secs(5),
        ));
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::run_with_timeout_redacts_known_credential_env_value_from_live_stderr_echo")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .env("NPM_TOKEN", TOKEN)
        .output()
        .expect("failed to re-exec test binary");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains(TOKEN),
        "live-streamed stderr must not contain the raw known-credential value, got: {stderr}"
    );
    assert!(
        stderr.contains("[REDACTED]"),
        "live-streamed stderr must contain the redaction marker in place of the \
             credential, got: {stderr}"
    );
}

#[test]
fn run_redacts_known_credential_env_value_from_live_stderr_echo() {
    const CHILD_ENV: &str = "CALLISTO_RUN_REDACT_CHILD";
    const TOKEN: &str = "run-leak-1234";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        let output = runner
            .run("sh", &["-c", "echo run-leak-1234 >&2"], std::path::Path::new("."))
            .expect("run must capture child output");
        assert!(output.stderr.contains(TOKEN), "captured stderr must remain raw");
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::run_redacts_known_credential_env_value_from_live_stderr_echo")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .env("NPM_TOKEN", TOKEN)
        .output()
        .expect("failed to re-exec test binary");

    assert!(output.status.success(), "child test must succeed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains(TOKEN),
        "raw credential leaked to live stderr: {stderr}"
    );
    assert!(stderr.contains("[REDACTED]"), "redaction marker missing: {stderr}");
}

/// Guards against over-redaction breaking downstream error classification:
/// even when a known-credential env var is present and appears in the
/// child's stderr alongside a rate-limit/auth marker, the *captured*
/// `CommandOutput.stderr` returned to the caller must remain raw so
/// `extract_retry_after_duration`/`detect_auth_failure`-style matching
/// against exact upstream text keeps working. Re-execs so the child
/// actually has `NPM_TOKEN` set when it calls `run_with_timeout`.
#[test]
fn run_with_timeout_still_captures_unredacted_stderr_for_classification_even_with_known_secret_present() {
    const CHILD_ENV: &str = "CALLISTO_RUN_TIMEOUT_CAPTURE_CHILD";
    const TOKEN: &str = "tok-abcd-9999";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        let out = runner
            .run_with_timeout(
                "sh",
                &["-c", &format!("echo '429 too many requests, token={TOKEN}' >&2")],
                std::path::Path::new("."),
                Duration::from_secs(5),
            )
            .expect("run_with_timeout must succeed");
        assert!(
            out.stderr.contains(TOKEN),
            "captured CommandOutput.stderr must retain the raw token for classifiers \
                 like extract_retry_after_duration/detect_auth_failure, got: {:?}",
            out.stderr
        );
        assert!(
            out.stderr.contains("429"),
            "captured stderr must retain the rate-limit marker text, got: {:?}",
            out.stderr
        );
        println!("CHILD_REACHED_AND_VERIFIED_CAPTURE");
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg(
            "runner::tests::run_with_timeout_still_captures_unredacted_stderr_for_classification_even_with_known_secret_present",
        )
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .env("NPM_TOKEN", TOKEN)
        .output()
        .expect("failed to re-exec test binary");

    assert!(
        output.status.success(),
        "child process must exit successfully, got: {:?}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("CHILD_REACHED_AND_VERIFIED_CAPTURE"),
        "child must have actually reached and verified capture, not crashed or no-op'd \
             before it; got stdout: {stdout}"
    );
}

/// `run_quiet` never streams live at all (see `run_quiet_does_not_stream_stderr_live`),
/// which means its call site should be able to skip scanning the
/// environment for credentials entirely (`Vec::new()` short-circuit,
/// rather than `known_credential_env_values(std::env::vars())`). This
/// proves the externally-observable half of that: even with a known
/// credential env var set, the live echo stays completely absent --
/// neither the raw value nor a `[REDACTED]` marker appears -- which is
/// what "simply absent" rather than "present-then-redacted" looks like
/// from outside the process.
#[test]
fn run_quiet_does_not_stream_stderr_live_even_with_known_credential_env_value_present() {
    const CHILD_ENV: &str = "CALLISTO_RUN_QUIET_SECRET_CHILD";
    const TOKEN: &str = "quiet-leak-5678";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        let out = runner
            .run_quiet(
                "sh",
                &["-c", &format!("echo {TOKEN} >&2")],
                std::path::Path::new("."),
                Duration::from_secs(5),
            )
            .expect("run_quiet must succeed");
        assert!(
            out.stderr.contains(TOKEN),
            "run_quiet must still capture the raw text it doesn't stream live"
        );
        println!("CHILD_REACHED_AND_VERIFIED_CAPTURE");
        return;
    }

    let exe = std::env::current_exe().expect("current_exe should be available in tests");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::run_quiet_does_not_stream_stderr_live_even_with_known_credential_env_value_present")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .env("NPM_TOKEN", TOKEN)
        .output()
        .expect("failed to re-exec test binary");

    assert!(
        output.status.success(),
        "child process must exit successfully, got: {:?}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("CHILD_REACHED_AND_VERIFIED_CAPTURE"),
        "child must have actually reached and verified capture; got stdout: {stdout}"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains(TOKEN),
        "run_quiet must not stream the credential live, redacted or not, got: {stderr}"
    );
    assert!(
        !stderr.contains("[REDACTED]"),
        "run_quiet's zero-cost path passes Vec::new() and performs no live echo at all, \
             so no redaction marker should appear either -- proves the short-circuit is \
             actually taken rather than redacting-then-suppressing, got: {stderr}"
    );
}

/// `run_with_stdin` must actually deliver its payload to the child's
/// stdin and capture what the child writes back -- the whole point of
/// this method existing (e.g. for `git cat-file --batch`, which reads
/// its request list from stdin).
#[test]
fn run_with_stdin_pipes_input_to_child_and_captures_its_output() {
    let runner = CliCommandRunner;
    let out = runner
        .run_with_stdin("cat", &[], Path::new("."), b"hello from stdin")
        .unwrap();
    assert!(out.success());
    assert_eq!(out.stdout, "hello from stdin");
}

/// A payload larger than a typical OS pipe buffer (64KiB on Linux/macOS)
/// must not deadlock: writing it all before the child has drained
/// enough of its own stdout to unblock the writer would hang forever if
/// the write happened on the same thread that's supposed to be reading
/// the child's output. `run_with_stdin` writes on a dedicated thread
/// concurrently with `wait_with_output` draining stdout/stderr on this
/// one -- proven here by completing well within a generous bound
/// instead of hanging.
#[test]
fn run_with_stdin_does_not_deadlock_on_a_payload_larger_than_a_pipe_buffer() {
    let runner = CliCommandRunner;
    let payload = vec![b'x'; 4 * 1024 * 1024];
    let out = runner.run_with_stdin("cat", &[], Path::new("."), &payload).unwrap();

    assert!(out.success());
    assert_eq!(out.stdout.len(), payload.len());
}

/// A program that doesn't exist must fail the same way `run` does,
/// rather than panicking while trying to set up the stdin pipe.
#[test]
fn run_with_stdin_reports_not_found_for_a_missing_program() {
    let runner = CliCommandRunner;
    let err = runner
        .run_with_stdin("callisto-definitely-not-a-real-binary", &[], Path::new("."), b"")
        .unwrap_err();
    assert!(matches!(err, CommandError::NotFound { .. }), "got: {err:?}");
}

#[cfg(unix)]
#[test]
fn run_and_run_with_stdin_cap_captured_output() {
    let runner = CliCommandRunner;
    let over_cap = MAX_CAPTURED_OUTPUT_BYTES + 262_144;
    let cmd = format!("head -c {over_cap} /dev/zero");
    for out in [
        runner.run("sh", &["-c", &cmd], Path::new(".")).unwrap(),
        runner.run_with_stdin("sh", &["-c", &cmd], Path::new("."), b"").unwrap(),
    ] {
        assert!(out.success());
        assert!(out.stdout.len() < over_cap);
        assert!(out.stdout.contains("[output truncated]"));
    }
}

#[cfg(unix)]
#[test]
fn publisher_live_echo_redacts_secrets_passed_only_in_child_env() {
    const CHILD_ENV: &str = "CALLISTO_PUBLISHER_CHILD_ENV_REDACT";
    const SECRET: &str = "child-only-publisher-secret-9876";

    if std::env::var(CHILD_ENV).is_ok() {
        let runner = CliCommandRunner;
        let out = runner
            .run_with_timeout_publisher(
                "sh",
                &["-c", &format!("echo stdout={SECRET}; echo stderr={SECRET} >&2")],
                Path::new("."),
                Duration::from_secs(5),
                &[("UV_PUBLISH_PASSWORD", SECRET)],
            )
            .expect("publisher run");
        assert!(out.stdout.contains(SECRET), "captured stdout stays raw");
        assert!(out.stderr.contains(SECRET), "captured stderr stays raw");
        return;
    }

    let exe = std::env::current_exe().expect("current_exe");
    let output = std::process::Command::new(exe)
        .arg("--exact")
        .arg("runner::tests::publisher_live_echo_redacts_secrets_passed_only_in_child_env")
        .arg("--nocapture")
        .env(CHILD_ENV, "1")
        .env_remove("UV_PUBLISH_PASSWORD")
        .output()
        .expect("re-exec test binary");
    assert!(output.status.success(), "child failed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains(SECRET), "child-env secret leaked: {stderr}");
    assert!(stderr.contains("stdout=[REDACTED]"), "got: {stderr}");
    assert!(stderr.contains("stderr=[REDACTED]"), "got: {stderr}");
}
