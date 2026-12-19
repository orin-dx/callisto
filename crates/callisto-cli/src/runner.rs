use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use callisto_model::{known_credential_env_values, redact_known_secrets, CommandError, CommandOutput, CommandRunner};

use crate::output::advise;

/// The most recent subprocess that exited non-zero, as a redacted summary a failing release can print after its error.
static LAST_FAILED_COMMAND: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Records `output` as the most recent failure when it failed, and hands it back.
fn noted(program: &str, output: CommandOutput) -> CommandOutput {
    if !output.success()
        && let Ok(mut last) = LAST_FAILED_COMMAND.lock()
    {
        *last = Some(format!("`{program}` {}", output.failure_summary()));
    }
    output
}

/// The summary of the most recent failed subprocess, if any; printed after an indeterminate release error.
pub fn last_failed_command() -> Option<String> {
    LAST_FAILED_COMMAND.lock().ok().and_then(|last| last.clone())
}

/// Caps retained subprocess output; the pipe is still drained past the cap so a chatty child cannot block.
const MAX_CAPTURED_OUTPUT_BYTES: usize = 10 * 1024 * 1024;

const RELEASE_CREDENTIALS: &[&str] = &[
    // The job's OIDC request: npm needs it for provenance and trusted publishing, twine for trusted publishing.
    "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "ACTIONS_ID_TOKEN_REQUEST_URL",
    "CARGO_REGISTRY_TOKEN",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "NPM_CONFIG_TOKEN",
    "NPM_TOKEN",
    "NODE_AUTH_TOKEN",
    "PYPI_TOKEN",
    "CALLISTO_PUBLISH_NPM_CONFIG",
    "TWINE_USERNAME",
    "TWINE_PASSWORD",
];

const ACTION_SECRET_INPUTS: &[&str] = &[
    "CARGO_REGISTRY_TOKEN",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "NPM_TOKEN",
    "PYPI_TOKEN",
    "CALLISTO_PUBLISH_NPM_CONFIG",
    "TWINE_USERNAME",
    "TWINE_PASSWORD",
];

struct ChildEnvironment<'a> {
    remove: &'a [&'a str],
    set: &'a [(&'a str, &'a str)],
}

/// The release credentials a tool reads from its own environment. Every other release
/// credential is removed from its child process, so a tool never sees a secret it does not use.
/// A tool absent here needs none; publishers receive theirs explicitly instead.
fn credentials_needed_by(tool: &str) -> &'static [&'static str] {
    match tool {
        "npm" | "pnpm" | "yarn" | "bun" => &[
            "NPM_CONFIG_TOKEN",
            "NPM_TOKEN",
            "NODE_AUTH_TOKEN",
            "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
            "ACTIONS_ID_TOKEN_REQUEST_URL",
        ],
        "twine" => &["ACTIONS_ID_TOKEN_REQUEST_TOKEN", "ACTIONS_ID_TOKEN_REQUEST_URL"],
        "cargo" => &["CARGO_REGISTRY_TOKEN"],
        // `gh` reads GH_TOKEN, and GITHUB_TOKEN when that is unset; it runs the attestation
        // check and every forge call, and refuses to run without a token.
        "gh" => &["GH_TOKEN", "GITHUB_TOKEN"],
        _ => &[],
    }
}

fn unrelated_credentials(program: &str) -> Vec<&'static str> {
    let tool = tool_name(program);
    let keep = credentials_needed_by(tool);
    RELEASE_CREDENTIALS
        .iter()
        .copied()
        .filter(|credential| !keep.contains(credential))
        .collect()
}

fn tool_name(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program)
}

fn is_named_cargo_registry_token(name: &std::ffi::OsStr) -> bool {
    const PREFIX: &[u8] = b"CARGO_REGISTRIES_";
    const SUFFIX: &[u8] = b"_TOKEN";
    name.to_str().is_some_and(|name| {
        let bytes = name.as_bytes();
        bytes
            .get(..PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
            && bytes
                .get(bytes.len().saturating_sub(SUFFIX.len())..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(SUFFIX))
    })
}

/// Gives a `git` child [`callisto_model::vcs::GIT_ENVIRONMENT`]; call before the child's own variables.
fn apply_git_environment(command: &mut std::process::Command, program: &str) {
    if tool_name(program) == "git" {
        command.envs(callisto_model::vcs::GIT_ENVIRONMENT);
    }
}

/// Every child process Callisto starts for a user-configured or external program: release credentials the tool does not
/// use, `remove`, and named Cargo registry tokens (for non-Cargo tools, or for Cargo when `CARGO_REGISTRY_TOKEN` is
/// removed) are taken out, after `set` is applied.
pub(crate) fn child_command(program: &str, remove: &[&str], set: &[(&str, &str)]) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    apply_git_environment(&mut command, program);
    for name in unrelated_credentials(program).into_iter().chain(remove.iter().copied()) {
        command.env_remove(name);
    }
    command.envs(set.iter().copied());
    remove_unrelated_cargo_registry_tokens(&mut command, program, remove);
    command
}

/// Drops named registry tokens from non-Cargo children and from Cargo children whose caller withholds
/// `CARGO_REGISTRY_TOKEN`; call after the child's variables.
fn remove_unrelated_cargo_registry_tokens(command: &mut std::process::Command, program: &str, remove: &[&str]) {
    let cargo_credentials_withheld = remove
        .iter()
        .any(|name| name.eq_ignore_ascii_case("CARGO_REGISTRY_TOKEN"));
    if tool_name(program) == "cargo" && !cargo_credentials_withheld {
        return;
    }
    let names: Vec<std::ffi::OsString> = std::env::vars_os()
        .map(|(name, _)| name)
        .chain(command.get_envs().map(|(name, _)| name.to_owned()))
        .filter(|name| is_named_cargo_registry_token(name))
        .collect();
    for name in names {
        command.env_remove(name);
    }
}

pub struct CliCommandRunner;

impl CommandRunner for CliCommandRunner {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        let mut command = child_command(program, &[], &[]);
        command.args(args).current_dir(cwd);
        let output = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output();

        match output {
            Ok(o) => {
                let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
                // Keep raw stderr available to callers for protocol/error
                // classification, but never leak credentials to the terminal.
                if !stderr.is_empty() {
                    let secrets = known_credential_env_values(std::env::vars());
                    advise(&mut std::io::stderr(), redact_known_secrets(&stderr, &secrets));
                }
                Ok(noted(
                    program,
                    CommandOutput {
                        exit_code: o.status.code(),
                        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
                        stderr,
                    },
                ))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(CommandError::NotFound {
                program: program.to_string(),
            }),
            Err(e) => Err(CommandError::Io {
                program: program.to_string(),
                message: e.to_string(),
            }),
        }
    }

    fn run_with_timeout(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
    ) -> Result<CommandOutput, CommandError> {
        // Credential values are scanned here, not in `run_with_timeout_impl`, so the impl stays pure and testable
        // with a synthetic secrets list (no process-env mutation racing parallel tests).
        run_with_timeout_impl(
            program,
            args,
            cwd,
            timeout,
            LiveEcho::STDERR,
            known_credential_env_values(std::env::vars()),
            ChildEnvironment { remove: &[], set: &[] },
        )
    }

    fn run_with_env(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        env: &[(&str, &str)],
    ) -> Result<CommandOutput, CommandError> {
        run_with_timeout_impl(
            program,
            args,
            cwd,
            callisto_model::LOCAL_GIT_TIMEOUT,
            LiveEcho::STDERR,
            known_credential_env_values(std::env::vars()),
            ChildEnvironment { remove: &[], set: env },
        )
    }

    fn run_with_timeout_env_filtered(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
        removed: &[&str],
    ) -> Result<CommandOutput, CommandError> {
        run_with_timeout_impl(
            program,
            args,
            cwd,
            timeout,
            LiveEcho::STDERR,
            known_credential_env_values(std::env::vars()),
            ChildEnvironment {
                remove: removed,
                set: &[],
            },
        )
    }

    fn run_with_timeout_publisher(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
        env: &[(&str, &str)],
    ) -> Result<CommandOutput, CommandError> {
        run_with_timeout_impl(
            program,
            args,
            cwd,
            timeout,
            LiveEcho::BOTH,
            known_credential_env_values(std::env::vars()),
            ChildEnvironment {
                remove: ACTION_SECRET_INPUTS,
                set: env,
            },
        )
    }

    fn run_quiet(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
    ) -> Result<CommandOutput, CommandError> {
        // Quiet mode never echoes stderr live (see `LiveEcho::NONE`
        // below), so there's nothing to redact -- pass an empty secrets
        // list rather than paying for an env scan that can only go unused.
        run_with_timeout_impl(
            program,
            args,
            cwd,
            timeout,
            LiveEcho::NONE,
            Vec::new(),
            ChildEnvironment { remove: &[], set: &[] },
        )
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        let mut command = child_command(program, &[], &[]);
        command.args(args).current_dir(cwd);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    CommandError::NotFound {
                        program: program.to_string(),
                    }
                } else {
                    CommandError::Io {
                        program: program.to_string(),
                        message: e.to_string(),
                    }
                }
            })?;

        // Write stdin on its own thread while `wait_with_output` drains stdout/stderr: a protocol like
        // `git cat-file --batch` replies per line, so a same-thread write could deadlock once a pipe buffer fills.
        let mut stdin_pipe = child.stdin.take().expect("stdin was requested as piped");
        let payload = stdin.to_vec();
        let writer = std::thread::spawn(move || {
            // A write error (e.g. `BrokenPipe` from an early-exiting child) is dropped; the child's exit code and stderr
            // are the caller-facing signal.
            drop(stdin_pipe.write_all(&payload));
            drop(stdin_pipe.flush());
        });

        let output = child.wait_with_output();
        // The writer only writes then drops its handle, so this join cannot block indefinitely.
        drop(writer.join());

        match output {
            Ok(o) => {
                let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
                if !stderr.is_empty() {
                    let secrets = known_credential_env_values(std::env::vars());
                    advise(&mut std::io::stderr(), redact_known_secrets(&stderr, &secrets));
                }
                Ok(noted(
                    program,
                    CommandOutput {
                        exit_code: o.status.code(),
                        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
                        stderr,
                    },
                ))
            }
            Err(e) => Err(CommandError::Io {
                program: program.to_string(),
                message: e.to_string(),
            }),
        }
    }
}

/// Which of a subprocess's streams [`run_with_timeout_impl`] prints live, to this process's stderr, as lines arrive.
/// Captured `CommandOutput` is identical either way; this only affects what the terminal shows while it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
struct LiveEcho {
    stdout: bool,
    stderr: bool,
}

impl LiveEcho {
    const NONE: Self = Self {
        stdout: false,
        stderr: false,
    };
    const STDERR: Self = Self {
        stdout: false,
        stderr: true,
    };
    /// A publish: pnpm prints its errors to stdout, so both streams are shown.
    const BOTH: Self = Self {
        stdout: true,
        stderr: true,
    };
}

/// Drains `reader` to its end and returns what it said, keeping at most [`MAX_CAPTURED_OUTPUT_BYTES`]; the rest is
/// read and dropped so the child never blocks on a full pipe.
///
/// With `echo`, each line is also written to this process's stderr with `secrets` redacted first (registry tools can
/// echo a credential verbatim). The returned text stays raw so classifiers keep matching exact upstream text. Lines
/// are read as bytes: a line iterator has no bound on a single line, so a flood with no newlines would buffer without
/// limit before it could be capped. A read the OS interrupted is retried; any other failed read is an error, since a
/// short capture would read as the child's whole output.
fn capture_stream(mut reader: impl Read, echo: bool, secrets: &[String]) -> std::io::Result<String> {
    let mut captured: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut pending_line: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 65536];
    let echo_line = |line: &mut Vec<u8>| {
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let line = redact_known_secrets(&String::from_utf8_lossy(line), secrets);
        advise(&mut std::io::stderr(), format_args!("{line}\n"));
    };
    let failed = loop {
        match reader.read(&mut chunk) {
            Ok(0) => break None,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => break Some(error),
            Ok(n) => {
                let data = &chunk[..n];
                if echo {
                    for &b in data {
                        if b == b'\n' {
                            echo_line(&mut pending_line);
                            pending_line.clear();
                        } else if pending_line.len() < MAX_CAPTURED_OUTPUT_BYTES {
                            pending_line.push(b);
                        }
                    }
                }
                if !truncated {
                    let take = data.len().min(MAX_CAPTURED_OUTPUT_BYTES - captured.len());
                    captured.extend_from_slice(&data[..take]);
                    truncated = take < data.len();
                }
            }
        }
    };
    if echo && !pending_line.is_empty() {
        echo_line(&mut pending_line);
    }
    if let Some(error) = failed {
        return Err(error);
    }
    let mut text = String::from_utf8_lossy(&captured).into_owned();
    if truncated {
        text.push_str("\n...[output truncated]\n");
    }
    Ok(text)
}

/// `live_secrets`: known-credential values (see
/// [`callisto_model::known_credential_env_values`]) to redact from each
/// line *before* it's echoed live to the terminal. This is
/// deliberately separate from -- and does not affect -- the `captured`
/// buffer that becomes the returned `CommandOutput.stderr`: that copy must
/// stay byte-for-byte raw so downstream classifiers (e.g.
/// `extract_retry_after_duration`, `detect_auth_failure`) can still match
/// exact upstream text. Callers pass the secrets list in rather than this
/// function reading the environment itself, keeping it pure and testable
/// with a synthetic list.
fn run_with_timeout_impl(
    program: &str,
    args: &[&str],
    cwd: &Path,
    timeout: Duration,
    echo: LiveEcho,
    live_secrets: Vec<String>,
    child_env: ChildEnvironment<'_>,
) -> Result<CommandOutput, CommandError> {
    let mut command = child_command(program, child_env.remove, child_env.set);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            CommandError::NotFound {
                program: program.to_string(),
            }
        } else {
            CommandError::Io {
                program: program.to_string(),
                message: e.to_string(),
            }
        }
    })?;

    // Read stdout/stderr in separate threads to prevent pipe-buffer deadlock
    // when the child produces output while we wait for it to exit.
    let stdout_handle = child.stdout.take().expect("stdout was piped");
    let stderr_handle = child.stderr.take().expect("stderr was piped");

    // Reader threads signal completion over a channel, not a join: a descendant that inherited the pipe fds keeps
    // `read()` blocked after the child exits, so `recv_timeout` bounds the wait.
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel::<std::io::Result<String>>();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel::<std::io::Result<String>>();

    let stdout_secrets = live_secrets.clone();
    std::thread::spawn(move || {
        drop(stdout_tx.send(capture_stream(stdout_handle, echo.stdout, &stdout_secrets)));
    });
    // Stderr streams line by line so publish progress (cargo/npm/twine write to stderr) appears in real time rather
    // than after the process exits. `echo` gates only the live printing; captured output is identical either way.
    std::thread::spawn(move || {
        drop(stderr_tx.send(capture_stream(stderr_handle, echo.stderr, &live_secrets)));
    });

    // Grace period to wait for the reader threads after the direct
    // child has exited (or been killed). Bounded so a lingering
    // descendant holding the pipe open can never hang the caller.
    const READER_GRACE: Duration = Duration::from_secs(3);

    let deadline = Instant::now() + timeout;
    // Most children exit within milliseconds, so the poll starts short and backs off.
    let mut poll = Duration::from_millis(1);
    let status = loop {
        match child.try_wait().map_err(|e| CommandError::Io {
            program: program.to_string(),
            message: e.to_string(),
        })? {
            Some(s) => break s,
            None => {
                if Instant::now() >= deadline {
                    drop(child.kill());
                    drop(child.wait());
                    // Reader threads are not joined: a descendant holding a pipe fd open could block `join()` forever, so they
                    // are abandoned after a bounded grace period (a thread leak until the fd closes, not a memory-safety issue).
                    let stdout = stdout_rx.recv_timeout(READER_GRACE).ok();
                    let stderr = stderr_rx.recv_timeout(READER_GRACE).ok();
                    if stdout.is_none() || stderr.is_none() {
                        advise(
                            &mut std::io::stderr(),
                            format_args!(
                                "warning: `{program}` timed out and a descendant process appears to still hold its \
                                 output pipes open; captured output may be incomplete\n"
                            ),
                        );
                    }
                    return Err(CommandError::TimedOut {
                        program: program.to_string(),
                        seconds: timeout.as_secs(),
                    });
                }
                std::thread::sleep(poll);
                poll = (poll * 2).min(Duration::from_millis(50));
            }
        }
    };

    // The direct child has exited on its own. Even so, a descendant
    // process can still hold the pipe fds open (e.g. a backgrounded
    // job spawned by a shell script), so bound the wait here too.
    let stdout_result = stdout_rx.recv_timeout(READER_GRACE);
    let stderr_result = stderr_rx.recv_timeout(READER_GRACE);
    // Incomplete output with a clean exit would read as an empty success to every classifier.
    let (Ok(stdout), Ok(stderr)) = (stdout_result, stderr_result) else {
        return Err(CommandError::Io {
            program: program.to_string(),
            message:
                "it exited but a descendant process still holds its output pipes open, so its output is incomplete"
                    .to_string(),
        });
    };
    let read_failed = |error: std::io::Error| CommandError::Io {
        program: program.to_string(),
        message: format!("reading its output failed: {error}"),
    };
    let (stdout, stderr) = (stdout.map_err(read_failed)?, stderr.map_err(read_failed)?);

    Ok(noted(
        program,
        CommandOutput {
            exit_code: status.code(),
            stdout,
            stderr,
        },
    ))
}

#[cfg(test)]
mod tests;
