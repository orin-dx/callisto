//! Bounded pipe-draining subprocess execution shared across callers that spawn real child processes.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::terminal::terminal_safe;
use crate::{redact_known_secrets, CommandError, CommandOutput, CredentialPolicy};

/// Caps retained subprocess output; the pipe is still drained past the cap so a chatty child cannot block.
pub const MAX_CAPTURED_OUTPUT_BYTES: usize = 10 * 1024 * 1024;

/// Serializes spawns: macOS has no `pipe2`, so a concurrent spawn can inherit another child's pipe before it is
/// marked close-on-exec and hold it open after that child exits.
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Grace period to wait for output-reader threads after the direct child has exited or been killed.
pub const READER_GRACE: Duration = Duration::from_secs(3);

/// Which of a subprocess's streams [`run_command_bounded`] echoes live as lines arrive. Captured [`CommandOutput`] is
/// identical either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveEcho {
    pub stdout: bool,
    pub stderr: bool,
}

impl LiveEcho {
    pub const NONE: Self = Self {
        stdout: false,
        stderr: false,
    };
    pub const STDERR: Self = Self {
        stdout: false,
        stderr: true,
    };
    /// A publish: pnpm prints its errors to stdout, so both streams are shown.
    pub const BOTH: Self = Self {
        stdout: true,
        stderr: true,
    };
}

/// Explicit environment removals and overrides for one child process.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChildEnvironment<'a> {
    pub remove: &'a [&'a str],
    pub set: &'a [(&'a str, &'a str)],
}

/// Execution parameters for [`run_command_bounded`].
pub struct RunOptions<'a> {
    pub timeout: Option<Duration>,
    pub stdin: Option<&'a [u8]>,
    pub echo: LiveEcho,
    pub live_secrets: Vec<String>,
    pub child_env: ChildEnvironment<'a>,
}

/// Drains `reader` to its end and returns what it said, keeping at most [`MAX_CAPTURED_OUTPUT_BYTES`]; the rest is
/// read and dropped so the child never blocks on a full pipe.
///
/// With `echo`, each line is also forwarded to `on_line` with `secrets` redacted first (registry tools can echo a
/// credential verbatim). The returned text stays raw so classifiers keep matching exact upstream text. Lines are read
/// as bytes: a line iterator has no bound on a single line, so a flood with no newlines would buffer without limit
/// before it could be capped. A read the OS interrupted is retried; any other failed read is an error, since a short
/// capture would read as the child's whole output.
pub fn capture_stream(
    mut reader: impl Read,
    echo: bool,
    secrets: &[String],
    mut on_line: impl FnMut(&str),
) -> std::io::Result<String> {
    let mut captured: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut pending_line: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 65536];
    let mut echo_line = |line: &mut Vec<u8>| {
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let line = terminal_safe(&redact_known_secrets(&String::from_utf8_lossy(line), secrets));
        on_line(&line);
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
        text.push_str(crate::TRUNCATION_MARKER);
    }
    Ok(text)
}

/// Runs `program` with bounded 10 MiB pipe-draining, optional stdin streaming, optional wall-clock timeout, credential
/// isolation via [`CredentialPolicy::child_command`], and redacted live line callbacks through `on_line`.
pub fn run_command_bounded<F>(
    program: &str,
    args: &[&str],
    cwd: &Path,
    options: RunOptions<'_>,
    on_line: F,
) -> Result<CommandOutput, CommandError>
where
    F: Fn(&str) + Send + Sync + 'static,
{
    let mut command = CredentialPolicy::child_command(program, options.child_env.remove, options.child_env.set);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(if options.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let spawned = {
        let _serialized = SPAWN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        command.spawn()
    };
    let mut child = spawned.map_err(|e| {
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

    // Write stdin on its own thread while reader threads drain stdout/stderr so line protocols cannot deadlock.
    let writer_rx = if let Some(stdin_bytes) = options.stdin {
        let mut stdin_pipe = child.stdin.take().expect("stdin was requested as piped");
        if stdin_bytes.is_empty() {
            drop(stdin_pipe);
            None
        } else {
            let (writer_tx, writer_rx) = std::sync::mpsc::channel::<std::io::Result<()>>();
            let payload = stdin_bytes.to_vec();
            std::thread::spawn(move || {
                let result = stdin_pipe.write_all(&payload).and_then(|()| stdin_pipe.flush());
                drop(writer_tx.send(result));
            });
            Some(writer_rx)
        }
    } else {
        None
    };

    let stdout_handle = child.stdout.take().expect("stdout was piped");
    let stderr_handle = child.stderr.take().expect("stderr was piped");

    // Reader threads signal completion over a channel, not a join: a descendant that inherited the pipe fds keeps
    // `read()` blocked after the child exits, so `recv_timeout` bounds the wait.
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel::<std::io::Result<String>>();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel::<std::io::Result<String>>();

    let on_line = Arc::new(on_line);
    let stdout_secrets = options.live_secrets.clone();
    let stdout_cb = Arc::clone(&on_line);
    std::thread::spawn(move || {
        let result = capture_stream(stdout_handle, options.echo.stdout, &stdout_secrets, |line| {
            stdout_cb(line);
        });
        drop(stdout_tx.send(result));
    });
    let stderr_cb = Arc::clone(&on_line);
    std::thread::spawn(move || {
        let result = capture_stream(stderr_handle, options.echo.stderr, &options.live_secrets, |line| {
            stderr_cb(line);
        });
        drop(stderr_tx.send(result));
    });

    let status = match options.timeout {
        None => child.wait().map_err(|e| CommandError::Io {
            program: program.to_string(),
            message: e.to_string(),
        })?,
        Some(timeout) => {
            let deadline = Instant::now() + timeout;
            let mut poll = Duration::from_millis(1);
            loop {
                match child.try_wait().map_err(|e| CommandError::Io {
                    program: program.to_string(),
                    message: e.to_string(),
                })? {
                    Some(status) => break status,
                    None => {
                        if Instant::now() >= deadline {
                            drop(child.kill());
                            drop(child.wait());
                            let stdout = stdout_rx.recv_timeout(READER_GRACE).ok();
                            let stderr = stderr_rx.recv_timeout(READER_GRACE).ok();
                            if stdout.is_none() || stderr.is_none() {
                                on_line(&format!(
                                    "warning: `{program}` timed out and a descendant process appears to still hold its \
                                     output pipes open; captured output may be incomplete"
                                ));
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
            }
        }
    };

    // Bound the reader wait even after normal exit: a backgrounded descendant can still hold a pipe fd open.
    let stdout_result = stdout_rx.recv_timeout(READER_GRACE);
    let stderr_result = stderr_rx.recv_timeout(READER_GRACE);
    let (Ok(stdout), Ok(stderr)) = (stdout_result, stderr_result) else {
        return Err(CommandError::Io {
            program: program.to_string(),
            message:
                "it exited but a descendant process still holds its output pipes open, so its output is incomplete"
                    .to_string(),
        });
    };
    if let Some(writer_rx) = writer_rx {
        drop(writer_rx.recv_timeout(READER_GRACE));
    }
    let read_failed = |error: std::io::Error| CommandError::Io {
        program: program.to_string(),
        message: format!("reading its output failed: {error}"),
    };
    let (stdout, stderr) = (stdout.map_err(read_failed)?, stderr.map_err(read_failed)?);

    Ok(CommandOutput {
        exit_code: status.code(),
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests;
