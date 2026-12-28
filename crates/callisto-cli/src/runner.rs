use std::path::Path;
use std::time::Duration;

use callisto_model::runner::{run_command_bounded, ChildEnvironment, LiveEcho, RunOptions};
use callisto_model::{known_credential_env_values, CommandError, CommandOutput, CommandRunner, CredentialPolicy};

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

fn advise_line(line: &str) {
    advise(&mut std::io::stderr(), format_args!("{line}\n"));
}

fn run_bounded(
    program: &str,
    args: &[&str],
    cwd: &Path,
    options: RunOptions<'_>,
) -> Result<CommandOutput, CommandError> {
    run_command_bounded(program, args, cwd, options, advise_line).map(|output| noted(program, output))
}

pub struct CliCommandRunner;

impl CommandRunner for CliCommandRunner {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        run_bounded(
            program,
            args,
            cwd,
            RunOptions {
                timeout: None,
                stdin: None,
                echo: LiveEcho::STDERR,
                live_secrets: known_credential_env_values(std::env::vars()),
                child_env: ChildEnvironment::default(),
            },
        )
    }

    fn run_with_timeout(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
    ) -> Result<CommandOutput, CommandError> {
        run_bounded(
            program,
            args,
            cwd,
            RunOptions {
                timeout: Some(timeout),
                stdin: None,
                echo: LiveEcho::STDERR,
                live_secrets: known_credential_env_values(std::env::vars()),
                child_env: ChildEnvironment::default(),
            },
        )
    }

    fn run_with_env(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        env: &[(&str, &str)],
    ) -> Result<CommandOutput, CommandError> {
        run_bounded(
            program,
            args,
            cwd,
            RunOptions {
                timeout: Some(callisto_model::LOCAL_GIT_TIMEOUT),
                stdin: None,
                echo: LiveEcho::STDERR,
                live_secrets: known_credential_env_values(std::env::vars()),
                child_env: ChildEnvironment { remove: &[], set: env },
            },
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
        run_bounded(
            program,
            args,
            cwd,
            RunOptions {
                timeout: Some(timeout),
                stdin: None,
                echo: LiveEcho::STDERR,
                live_secrets: known_credential_env_values(std::env::vars()),
                child_env: ChildEnvironment {
                    remove: removed,
                    set: &[],
                },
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
        let live_secrets = known_credential_env_values(
            std::env::vars().chain(env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))),
        );
        run_bounded(
            program,
            args,
            cwd,
            RunOptions {
                timeout: Some(timeout),
                stdin: None,
                echo: LiveEcho::BOTH,
                live_secrets,
                child_env: ChildEnvironment {
                    remove: CredentialPolicy::ACTION_SECRET_INPUTS,
                    set: env,
                },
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
        // Quiet mode never echoes live, so skip scanning the process environment for secrets.
        run_bounded(
            program,
            args,
            cwd,
            RunOptions {
                timeout: Some(timeout),
                stdin: None,
                echo: LiveEcho::NONE,
                live_secrets: Vec::new(),
                child_env: ChildEnvironment::default(),
            },
        )
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        run_bounded(
            program,
            args,
            cwd,
            RunOptions {
                timeout: None,
                stdin: Some(stdin),
                echo: LiveEcho::STDERR,
                live_secrets: known_credential_env_values(std::env::vars()),
                child_env: ChildEnvironment::default(),
            },
        )
    }
}

#[cfg(test)]
mod tests;
