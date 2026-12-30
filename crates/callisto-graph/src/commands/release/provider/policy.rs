//! Wall-clock and retry policy shared by every release provider.

use std::path::Path;
use std::time::Duration;

use callisto_model::{CommandError, CommandOutput, CommandRunner, ProviderObservationV1};

use crate::GraphError;

/// Wall-clock deadlines for every command the release path issues. Without
/// them one hung provider consumes the whole CI job budget; a breach surfaces
/// as `CommandError::TimedOut` (E025) and, after `Attempting` is persisted,
/// fails closed exactly as any other dispatch error.
pub(crate) mod timeouts {
    use std::time::Duration;

    /// `cargo publish`, `npm publish`, `python -m build`, `uv publish`.
    pub(crate) const PUBLISH: Duration = Duration::from_secs(900);
    /// The subprocess deadline around one registry query (`cargo info`, `npm view`, `curl` PyPI simple index).
    pub(crate) const REGISTRY_QUERY: Duration = Duration::from_secs(300);
    /// `gh attestation verify`.
    pub(crate) const ATTESTATION_VERIFY: Duration = Duration::from_secs(120);
    /// `gh api`.
    pub(crate) const FORGE_API: Duration = Duration::from_secs(60);
    /// `git ls-remote`.
    pub(crate) const GIT_LS_REMOTE: Duration = Duration::from_secs(60);
    /// `git push`.
    pub(crate) const GIT_PUSH: Duration = Duration::from_secs(120);
    /// `gh release create`.
    pub(crate) const FORGE_RELEASE_CREATE: Duration = Duration::from_secs(120);
    /// `gh release upload`.
    pub(crate) const FORGE_ASSET_UPLOAD: Duration = Duration::from_secs(600);
    /// Purely local git reads (`rev-parse`, `for-each-ref`, `remote get-url`).
    pub(crate) const LOCAL_GIT: Duration = callisto_model::LOCAL_GIT_TIMEOUT;
}

/// External programs and the remote name the release path invokes.
pub(crate) mod programs {
    pub(crate) const GIT: &str = "git";
    pub(crate) const GH: &str = "gh";
    pub(crate) const CARGO: &str = "cargo";
    pub(crate) const NPM: &str = "npm";
    /// The PyPI simple-index observation query (`curl -sS -i`).
    pub(crate) const CURL: &str = "curl";
    /// The remote whose push URLs are the trusted release destinations.
    pub(crate) const GIT_REMOTE: &str = "origin";
    /// Keeps a mirror `origin` from refusing, or widening, an explicit tag push.
    pub(crate) const GIT_REMOTE_NOT_MIRROR: &str = "remote.origin.mirror=false";
}

/// Total tries for one read-only observation, including the first.
pub(crate) const OBSERVATION_MAX_ATTEMPTS: u32 = 5;

/// Longest single wait, and the clamp applied to a server's `Retry-After`.
pub(crate) const OBSERVATION_BACKOFF_CAP: Duration = Duration::from_secs(300);

/// Exponential backoff between observation attempts: 2s, 4s, 8s, 16s.
pub(crate) fn observation_backoff(attempt: u32) -> Duration {
    Duration::from_secs(2u64.saturating_pow(attempt + 1)).min(OBSERVATION_BACKOFF_CAP)
}

/// How long a version this run just published may take to appear on its registry's read path.
///
/// Sized to the cache lifetime of the read the observation uses, plus a minute of slack: npm serves a package's
/// document with `max-age=300` (a missing package's 404 too), so a read that primed the cache just before the publish
/// can answer stale for up to five minutes. `cargo publish` waits for the index itself.
pub(crate) fn default_visibility_window(ecosystem: callisto_model::Ecosystem) -> Duration {
    match ecosystem {
        callisto_model::Ecosystem::Npm | callisto_model::Ecosystem::Pypi => Duration::from_secs(360),
        callisto_model::Ecosystem::Cargo => Duration::from_secs(120),
    }
}

/// The waits between looks at a version that is not yet visible: 15s, 45s, 2m, then 3m steps.
///
/// A look is the first thing done after the publishes are issued, so a registry that purges its cache shows the
/// version at once, and the earlier packages of a release have aged by the time the last is looked at. What is left
/// is a stale cache that expires on its own, up to five minutes after it was filled, so the looks are spaced to catch
/// that, not to poll: five looks cover the default six-minute window.
pub(crate) fn visibility_backoff(attempt: u32) -> Duration {
    const STEPS: [u64; 3] = [15, 45, 120];
    const LAST_STEP: u64 = 180;
    Duration::from_secs(
        usize::try_from(attempt)
            .ok()
            .and_then(|index| STEPS.get(index))
            .copied()
            .unwrap_or(LAST_STEP),
    )
}

/// Retries `attempt` while it reports `Transient`, until `window` of waiting is spent; the last answer is then reported.
///
/// Unlike [`retry_observation`] the bound is time, not tries: how long a registry lags is a property of the registry,
/// not of how many times it was asked.
pub(crate) fn retry_within_window<T>(
    sleeper: &dyn Sleeper,
    window: Duration,
    mut attempt: impl FnMut() -> Result<Attempt<T>, GraphError>,
) -> Result<T, GraphError> {
    let mut waited = Duration::ZERO;
    let mut index = 0;
    loop {
        match attempt()? {
            Attempt::Settled(value) => return Ok(value),
            Attempt::Transient { value, retry_after } => {
                let remaining = window.saturating_sub(waited);
                if remaining.is_zero() {
                    return Ok(value);
                }
                let wait = retry_after
                    .unwrap_or_else(|| visibility_backoff(index))
                    .clamp(Duration::from_secs(1), OBSERVATION_BACKOFF_CAP)
                    .min(remaining);
                sleeper.sleep(wait);
                waited += wait;
                index += 1;
            }
        }
    }
}

/// Re-observes this run's own publish while the registry reads `Absent` or cannot be asked, for up to `window`; any
/// other answer is final. Each `observe` is one look: its own retries would wait outside the window.
pub(crate) fn observe_within_window(
    sleeper: &dyn Sleeper,
    window: Duration,
    mut observe: impl FnMut() -> Result<Attempt<ProviderObservationV1>, GraphError>,
) -> Result<ProviderObservationV1, GraphError> {
    retry_within_window(sleeper, window, || {
        Ok(match observe()? {
            Attempt::Settled(
                observation @ (ProviderObservationV1::Absent | ProviderObservationV1::Indeterminate { .. }),
            ) => Attempt::Transient {
                value: observation,
                retry_after: None,
            },
            attempt => attempt,
        })
    })
}

/// GitHub's reads lag its writes by seconds; waits of 2s to 32s cover about a minute.
pub(crate) const EFFECT_VISIBILITY_ATTEMPTS: u32 = 6;

/// Re-observes this run's own effect while it reads `Absent`; any other answer is final.
pub(crate) fn observe_until_visible(
    sleeper: &dyn Sleeper,
    mut observe: impl FnMut() -> Result<ProviderObservationV1, GraphError>,
) -> Result<ProviderObservationV1, GraphError> {
    let mut index = 0;
    loop {
        let observation = observe()?;
        if !matches!(observation, ProviderObservationV1::Absent) || index + 1 >= EFFECT_VISIBILITY_ATTEMPTS {
            return Ok(observation);
        }
        sleeper.sleep(observation_backoff(index));
        index += 1;
    }
}

/// One attempt's result: either it settled the question, or it left the answer
/// unknown for a reason that may resolve on its own.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Attempt<T> {
    Settled(T),
    /// `value` is the answer to report if every attempt is exhausted.
    Transient {
        value: T,
        retry_after: Option<Duration>,
    },
}

/// The wall-clock wait, injected so tests exercise the schedule without it.
pub(crate) trait Sleeper: Sync {
    fn sleep(&self, duration: Duration);
}

pub(crate) struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(scaled_for_tests(duration));
    }
}

/// Test-only, like cargo's `__CARGO_TEST_*`: e2e tests can't inject a `Sleeper`.
fn scaled_for_tests(duration: Duration) -> Duration {
    match std::env::var("__CALLISTO_TEST_SLEEP_SCALE") {
        Ok(raw) => match raw.parse::<f64>() {
            Ok(scale) if scale.is_finite() && scale >= 0.0 => duration.mul_f64(scale),
            _ => duration,
        },
        Err(_) => duration,
    }
}

/// A command that could not be run at all (timed out or failed to spawn), unlike one that ran and exited non-zero.
#[derive(Debug)]
pub(crate) struct CommandUnavailable;

/// Translates a timeout or I/O failure into `CommandUnavailable` so `retry_observation` can retry it, instead
/// of propagating a hard `GraphError`. `NotFound` stays a hard error: retrying can't install a missing program.
pub(crate) fn run_observation(
    runner: &dyn CommandRunner,
    program: &str,
    args: &[&str],
    cwd: &Path,
    timeout: Duration,
    quiet: bool,
) -> Result<Result<CommandOutput, CommandUnavailable>, GraphError> {
    let result = if quiet {
        runner.run_quiet(program, args, cwd, timeout)
    } else {
        runner.run_with_timeout(program, args, cwd, timeout)
    };
    match result {
        Ok(output) => Ok(Ok(output)),
        Err(CommandError::TimedOut { .. } | CommandError::Io { .. }) => Ok(Err(CommandUnavailable)),
        Err(other) => Err(other.into()),
    }
}

/// The one bounded retry in the release path. It wraps read-only observations
/// only: an effect (publish, push, release create, asset upload) is never
/// re-issued from here, because a transient error cannot prove the first
/// attempt did not take effect.
pub(crate) fn retry_observation<T>(
    sleeper: &dyn Sleeper,
    attempt: impl FnMut() -> Result<Attempt<T>, GraphError>,
) -> Result<T, GraphError> {
    retry_observation_within(sleeper, None, attempt)
}

/// [`retry_observation`] that stops retrying once `patience` of waiting is spent, and reports the last answer. A
/// caller that is itself waiting out a window gives its look the window that is left, so a registry that asks for
/// long waits cannot hold the look past it.
pub(crate) fn retry_observation_within<T>(
    sleeper: &dyn Sleeper,
    patience: Option<Duration>,
    mut attempt: impl FnMut() -> Result<Attempt<T>, GraphError>,
) -> Result<T, GraphError> {
    let mut exhausted = None;
    let mut waited = Duration::ZERO;
    for index in 0..OBSERVATION_MAX_ATTEMPTS {
        match attempt()? {
            Attempt::Settled(value) => return Ok(value),
            Attempt::Transient { value, retry_after } => {
                exhausted = Some(value);
                if index + 1 < OBSERVATION_MAX_ATTEMPTS {
                    let wait = retry_after
                        .unwrap_or_else(|| observation_backoff(index))
                        .min(OBSERVATION_BACKOFF_CAP);
                    let wait = patience.map_or(wait, |patience| wait.min(patience.saturating_sub(waited)));
                    if wait.is_zero() && patience.is_some() {
                        break;
                    }
                    sleeper.sleep(wait);
                    waited += wait;
                }
            }
        }
    }
    Ok(exhausted.expect("at least one attempt always runs"))
}

#[cfg(test)]
pub(crate) mod tests;
