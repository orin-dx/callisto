use std::path::Path;
use std::time::Duration;

/// The minimum `git` version callisto supports, as a [`semver::VersionReq`] grammar string
/// consumed directly by [`check_git_version`] — the single place this floor is defined, so
/// the requirement used for the actual comparison and the one rendered in
/// [`CommandError::IncompatibleVersion`]'s message can never drift apart.
pub const REQUIRED_GIT: &str = ">=2.20";

/// The deadline for purely local git reads (`rev-parse`, `for-each-ref`, `remote get-url`, `diff --cached`).
pub const LOCAL_GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// Marker appended to captured stdout or stderr when output exceeds [`crate::runner::MAX_CAPTURED_OUTPUT_BYTES`].
pub const TRUNCATION_MARKER: &str = "\n...[output truncated]\n";

/// Trait for executing subprocess commands.
pub trait CommandRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError>;

    /// Run a command with a hard wall-clock timeout. If the process does not
    /// exit before `timeout` elapses it is killed and
    /// [`CommandError::TimedOut`] is returned.
    ///
    /// The default implementation ignores `timeout` and delegates to [`Self::run`].
    /// Implementors that control a real subprocess should override this with an
    /// actual deadline check.
    fn run_with_timeout(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _timeout: Duration,
    ) -> Result<CommandOutput, CommandError> {
        self.run(program, args, cwd)
    }

    /// Run a child after removing selected inherited environment variables.
    /// The default fails closed: runners that spawn real subprocesses must implement filtering explicitly.
    fn run_with_timeout_env_filtered(
        &self,
        program: &str,
        _args: &[&str],
        _cwd: &Path,
        _timeout: Duration,
        removed: &[&str],
    ) -> Result<CommandOutput, CommandError> {
        if removed.is_empty() {
            return self.run_with_timeout(program, _args, _cwd, _timeout);
        }
        Err(CommandError::Unsupported {
            program: program.to_string(),
            reason: "this command runner does not support filtering the child environment".to_string(),
        })
    }

    /// Run a child with extra environment variables, such as `GIT_INDEX_FILE` for a git command on a temporary index.
    /// Runners without an explicit child-environment implementation fail closed.
    fn run_with_env(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        env: &[(&str, &str)],
    ) -> Result<CommandOutput, CommandError> {
        if env.is_empty() {
            return self.run(program, args, cwd);
        }
        Err(CommandError::Unsupported {
            program: program.to_string(),
            reason: "this command runner does not support a child environment".to_string(),
        })
    }

    /// Run a publisher with credentials supplied only to that child.
    /// Runners without an explicit child-environment implementation fail closed.
    fn run_with_timeout_publisher(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
        env: &[(&str, &str)],
    ) -> Result<CommandOutput, CommandError> {
        if env.is_empty() {
            return self.run_with_timeout(program, args, cwd, timeout);
        }
        Err(CommandError::Unsupported {
            program: program.to_string(),
            reason: "this command runner does not support a publisher child environment".to_string(),
        })
    }

    /// Like [`Self::run_with_timeout`], but for an internal existence/probe
    /// check whose stderr looks like a failure on the common path (e.g.
    /// `npm view` against an unpublished package prints a 404-shaped "not
    /// found" to stderr normally) -- unlike a real, user-facing mutating
    /// command, this must not stream that noise live to the terminal, only
    /// capture it into [`CommandOutput`] for the caller to classify.
    ///
    /// Default implementation just delegates to [`Self::run_with_timeout`]
    /// (streams live); implementors doing their own live-streaming should
    /// override this to suppress it for probe calls.
    fn run_quiet(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        timeout: Duration,
    ) -> Result<CommandOutput, CommandError> {
        self.run_with_timeout(program, args, cwd, timeout)
    }

    /// Like [`Self::run`], but pipes `stdin` to the child, for a line protocol such as `git cat-file --batch` or
    /// `git grep -f -` that takes many inputs in one process.
    ///
    /// Required: a runner that answered with [`CommandError::Unsupported`] here would silently send its callers down a
    /// per-item path instead.
    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError>;
}

/// Output from executing a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }

    /// Whether captured stdout hit the capture cap and must not be parsed as complete output.
    pub fn stdout_truncated(&self) -> bool {
        // The marker follows a full cap of captured bytes, so shorter output that merely ends with it is complete.
        self.stdout.len() >= crate::runner::MAX_CAPTURED_OUTPUT_BYTES + TRUNCATION_MARKER.len()
            && self.stdout.ends_with(TRUNCATION_MARKER)
    }

    pub fn stdout_trimmed(&self) -> &str {
        self.stdout.trim()
    }

    /// Redacts known registry/VCS credential env-var values and any URL
    /// userinfo component from this command's raw stderr before it's
    /// embedded in a caller's user-facing error -- a failing subprocess
    /// invocation can surface an authenticated remote URL (e.g. GitHub
    /// Actions' `https://x-access-token:TOKEN@github.com/...`) verbatim in
    /// its own error output, and that text flows into `--format json` and
    /// miette diagnostic output downstream.
    ///
    /// Delegates to [`crate::redact_command_stderr`], the single shared
    /// definition of how this workspace redacts subprocess stderr.
    pub fn redacted_stderr(&self) -> String {
        crate::registry::redact_command_stderr(&self.stderr)
    }

    /// How a failed run reads to a user: its exit, then the redacted end of stderr and of stdout. Both, because some
    /// tools (pnpm, twine) print their error on stdout while stderr holds only warnings.
    pub fn failure_summary(&self) -> String {
        let status = match self.exit_code {
            Some(code) => format!("exited with status {code}"),
            None => "was killed by a signal".to_owned(),
        };
        let printed: Vec<String> = [&self.stderr, &self.stdout]
            .into_iter()
            .map(|stream| output_tail(&crate::registry::redact_command_stderr(stream)).to_owned())
            .filter(|tail| !tail.is_empty())
            .collect();
        if printed.is_empty() {
            status
        } else {
            format!("{status}: {}", printed.join("\n"))
        }
    }
}

const FAILURE_TAIL_LINES: usize = 20;
const FAILURE_TAIL_BYTES: usize = 2048;

/// The trimmed end of `text`: at most [`FAILURE_TAIL_LINES`] lines and [`FAILURE_TAIL_BYTES`] bytes.
fn output_tail(text: &str) -> &str {
    let text = text.trim();
    let start = text
        .rmatch_indices('\n')
        .nth(FAILURE_TAIL_LINES - 1)
        .map_or(0, |(index, _)| index + 1);
    let mut start = start.max(text.len().saturating_sub(FAILURE_TAIL_BYTES));
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].trim_start()
}

/// Errors occurring during command execution.
#[derive(Clone, Debug, thiserror::Error, miette::Diagnostic, PartialEq, Eq)]
pub enum CommandError {
    #[error("`{program}` was not found; callisto requires it to be available")]
    #[diagnostic(code(E020), help("Ensure program is installed and available on system PATH."))]
    NotFound { program: String },

    #[error("`{program}` reports version `{found}`, but callisto requires {required}")]
    #[diagnostic(code(E021), help("Upgrade `{program}` to a version matching `{required}`."))]
    IncompatibleVersion {
        program: String,
        found: String,
        required: String,
    },

    #[error("executing `{program}` is not supported on this surface: {reason}")]
    #[diagnostic(code(E022), help("Run this command on a surface where `{program}` can be executed."))]
    Unsupported { program: String, reason: String },

    #[error("`{program}` failed: {}", .output.failure_summary())]
    #[diagnostic(code(E023), help("Inspect the reported output to diagnose why `{program}` failed."))]
    Failed { program: String, output: CommandOutput },

    #[error("failed to run `{program}`: {message}")]
    #[diagnostic(code(E024), help("Check that `{program}` is installed and executable, then retry."))]
    Io { program: String, message: String },

    #[error("`{program}` timed out after {seconds}s")]
    #[diagnostic(code(E025), help("The process did not exit within the allowed time. This usually indicates a network stall or a registry that is unreachable. A publish command is stopped after 15 minutes unless the registry sets `publish-timeout` in callisto.toml."))]
    TimedOut { program: String, seconds: u64 },
}

/// Returns the leading run of ASCII digits in `s`, stopping at the first
/// non-digit character (or the end of the string). Used to strip anything
/// `semver` would otherwise interpret as pre-release/build metadata (a
/// hyphen or plus) or a non-numeric trailing suffix, since a git version's
/// own reported string was never intended to carry semver's meaning for
/// those -- see [`check_version`]'s doc comment.
fn leading_digits(s: &str) -> &str {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    &s[..end]
}

/// Validates git version against the [`REQUIRED_GIT`] floor.
///
/// # Errors
///
/// [`CommandError::IncompatibleVersion`] when `reported` is below the floor or carries no version.
pub fn check_git_version(reported: &str) -> Result<(), CommandError> {
    check_version("git", reported, REQUIRED_GIT)
}

/// Validates `program`'s raw `--version` output against `required`, a [`semver::VersionReq`] string.
///
/// `reported` is the tool's own wording (e.g. `"git version 2.39.5"`, `"...2.39.5.windows.1"`, `"Poetry (version
/// 2.2.1)"`). The first word starting with a digit is the version; only its leading `major.minor.patch` is parsed, each
/// component truncated at its first non-digit (`5-rc1` -> `5`, `1)` -> `1`), because semver would read a hyphenated
/// build tag as a pre-release that no plain requirement matches. Extra components are ignored and a missing minor or
/// patch is `0`.
///
/// # Errors
///
/// [`CommandError::IncompatibleVersion`] when the version does not meet `required` or cannot be read.
pub fn check_version(program: &str, reported: &str, required: &str) -> Result<(), CommandError> {
    let incompatible = || CommandError::IncompatibleVersion {
        program: program.to_string(),
        found: reported.trim().to_string(),
        required: required.to_string(),
    };

    let version_str = reported.trim();
    let digits = version_str
        .split_whitespace()
        .find(|word| word.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .unwrap_or(version_str);

    let mut parts = digits.splitn(4, '.').take(3);
    let major = leading_digits(parts.next().unwrap_or("0"));
    let minor = leading_digits(parts.next().unwrap_or("0"));
    let patch = leading_digits(parts.next().unwrap_or("0"));
    let core = format!("{major}.{minor}.{patch}");

    let version = semver::Version::parse(&core).map_err(|_parse_err| incompatible())?;
    let required = semver::VersionReq::parse(required).map_err(|_parse_err| incompatible())?;

    if required.matches(&version) {
        Ok(())
    } else {
        Err(incompatible())
    }
}

#[cfg(test)]
mod tests;
