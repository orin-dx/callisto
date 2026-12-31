use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

/// Hands back one scripted `run`/`run_quiet`/`run_with_timeout` result per call, in order.
struct ScriptedCommand(Mutex<VecDeque<Result<CommandOutput, CommandError>>>);

impl ScriptedCommand {
    fn new(results: Vec<Result<CommandOutput, CommandError>>) -> Self {
        Self(Mutex::new(results.into()))
    }
}

impl CommandRunner for ScriptedCommand {
    fn run(&self, _program: &str, _args: &[&str], _cwd: &std::path::Path) -> Result<CommandOutput, CommandError> {
        self.0.lock().unwrap().pop_front().expect("no more scripted results")
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &std::path::Path,
        _stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.run(program, args, cwd)
    }
}

fn ok_output() -> CommandOutput {
    CommandOutput {
        exit_code: Some(0),
        stdout: String::new(),
        stderr: String::new(),
    }
}

/// A timed-out command must become `CommandUnavailable`, not propagate as a hard `GraphError`.
#[test]
fn a_timed_out_command_is_unavailable_not_a_hard_error() {
    let runner = ScriptedCommand::new(vec![Err(CommandError::TimedOut {
        program: "cargo".to_string(),
        seconds: 300,
    })]);
    let result = run_observation(&runner, "cargo", &[], std::path::Path::new("."), Duration::ZERO, true);
    assert!(matches!(result, Ok(Err(CommandUnavailable))));
}

#[test]
fn an_io_failure_is_unavailable_not_a_hard_error() {
    let runner = ScriptedCommand::new(vec![Err(CommandError::Io {
        program: "git".to_string(),
        message: "broken pipe".to_string(),
    })]);
    let result = run_observation(&runner, "git", &[], std::path::Path::new("."), Duration::ZERO, false);
    assert!(matches!(result, Ok(Err(CommandUnavailable))));
}

/// A missing program can never resolve by retrying, so it stays a hard error.
#[test]
fn a_missing_program_is_still_a_hard_error() {
    let runner = ScriptedCommand::new(vec![Err(CommandError::NotFound {
        program: "cargo".to_string(),
    })]);
    let result = run_observation(&runner, "cargo", &[], std::path::Path::new("."), Duration::ZERO, true);
    assert!(matches!(
        result,
        Err(GraphError::Command(CommandError::NotFound { .. }))
    ));
}

#[test]
fn a_successful_run_passes_the_output_through() {
    let runner = ScriptedCommand::new(vec![Ok(ok_output())]);
    let result = run_observation(&runner, "cargo", &[], std::path::Path::new("."), Duration::ZERO, true);
    assert_eq!(result.unwrap().unwrap(), ok_output());
}

/// Composes `run_observation` with `retry_observation` so a command that times out once still retries and settles.
#[test]
fn a_write_not_yet_visible_is_observed_again_until_it_appears() {
    let sleeper = RecordingSleeper::new();
    let mut answers = vec![
        ProviderObservationV1::Absent,
        ProviderObservationV1::Absent,
        ProviderObservationV1::Indeterminate {
            cause: callisto_model::ProviderIndeterminateCause::CommandFailed,
        },
    ]
    .into_iter();
    let observed = observe_until_visible(&sleeper, || Ok(answers.next().unwrap())).unwrap();
    assert!(matches!(observed, ProviderObservationV1::Indeterminate { .. }));
    assert_eq!(sleeper.waits(), vec![Duration::from_secs(2), Duration::from_secs(4)]);
}

#[test]
fn a_write_that_never_appears_is_reported_absent_after_about_a_minute() {
    let sleeper = RecordingSleeper::new();
    let mut calls = 0;
    let observed = observe_until_visible(&sleeper, || {
        calls += 1;
        Ok(ProviderObservationV1::Absent)
    })
    .unwrap();
    assert!(matches!(observed, ProviderObservationV1::Absent));
    assert_eq!(calls, EFFECT_VISIBILITY_ATTEMPTS);
    assert_eq!(sleeper.waits().iter().sum::<Duration>(), Duration::from_secs(62));
}

fn transient_asking_for(wait: Duration) -> Result<Attempt<u32>, GraphError> {
    Ok(Attempt::Transient {
        value: 7,
        retry_after: Some(wait),
    })
}

/// A registry that asks for five minutes between tries cannot hold a look past the patience it was given.
#[test]
fn retry_observation_within_waits_no_longer_than_its_patience() {
    let sleeper = RecordingSleeper::new();
    let mut tries = 0;

    let result = retry_observation_within(&sleeper, Some(Duration::from_secs(20)), || {
        tries += 1;
        transient_asking_for(Duration::from_secs(300))
    });

    assert_eq!(result, Ok(7));
    assert_eq!(sleeper.waits(), vec![Duration::from_secs(20)]);
    assert_eq!(tries, 2, "one try, the wait that is left, one more try");
}

#[test]
fn retry_observation_within_with_no_patience_left_tries_once() {
    let sleeper = RecordingSleeper::new();
    let mut tries = 0;

    let result = retry_observation_within(&sleeper, Some(Duration::ZERO), || {
        tries += 1;
        transient_asking_for(Duration::from_secs(2))
    });

    assert_eq!(result, Ok(7));
    assert!(sleeper.waits().is_empty());
    assert_eq!(tries, 1);
}

#[test]
fn retry_observation_without_patience_is_unbounded_by_time() {
    let sleeper = RecordingSleeper::new();

    let result = retry_observation(&sleeper, || transient_asking_for(Duration::from_secs(300)));

    assert_eq!(result, Ok(7));
    assert_eq!(sleeper.waits(), vec![Duration::from_secs(300); 4]);
}

#[test]
fn retry_observation_recovers_from_one_timed_out_attempt() {
    let runner = ScriptedCommand::new(vec![
        Err(CommandError::TimedOut {
            program: "cargo".to_string(),
            seconds: 300,
        }),
        Ok(ok_output()),
    ]);
    let sleeper = RecordingSleeper::new();
    let result = retry_observation(&sleeper, || {
        match run_observation(&runner, "cargo", &[], std::path::Path::new("."), Duration::ZERO, true)? {
            Ok(output) => Ok(Attempt::Settled(output)),
            Err(CommandUnavailable) => Ok(Attempt::Transient {
                value: ok_output(),
                retry_after: None,
            }),
        }
    });
    assert_eq!(result, Ok(ok_output()));
    assert_eq!(sleeper.waits(), vec![Duration::from_secs(2)]);
}

fn transient_answer() -> Result<Attempt<&'static str>, GraphError> {
    Ok(Attempt::Transient {
        value: "absent",
        retry_after: None,
    })
}

/// The registry never shows the version: the whole window is waited out, no more and no less, then the last answer
/// is reported.
#[test]
fn a_version_that_never_appears_waits_the_whole_window_and_no_longer() {
    let sleeper = RecordingSleeper::new();
    let window = Duration::from_secs(360);
    let result = retry_within_window(&sleeper, window, transient_answer);
    assert_eq!(result, Ok("absent"));
    let waits = sleeper.waits();
    assert_eq!(waits.iter().sum::<Duration>(), window);
    assert_eq!(
        waits,
        [15, 45, 120, 180].map(Duration::from_secs),
        "an immediate look, then a few spaced ones that span the window"
    );
}

/// A version that shows up partway through is returned as soon as it does, without waiting out the rest.
#[test]
fn a_version_that_appears_stops_the_wait() {
    let sleeper = RecordingSleeper::new();
    let tries = std::cell::Cell::new(0);
    let result = retry_within_window(&sleeper, Duration::from_secs(360), || {
        tries.set(tries.get() + 1);
        if tries.get() < 3 {
            transient_answer()
        } else {
            Ok(Attempt::Settled("exact"))
        }
    });
    assert_eq!(result, Ok("exact"));
    assert_eq!(sleeper.waits(), [15, 45].map(Duration::from_secs));
}

/// A server's own `Retry-After` is honoured, but never past the end of the window.
#[test]
fn a_retry_after_is_honoured_but_clipped_to_the_remaining_window() {
    let sleeper = RecordingSleeper::new();
    let result = retry_within_window(&sleeper, Duration::from_secs(100), || {
        Ok(Attempt::Transient {
            value: (),
            retry_after: Some(Duration::from_secs(70)),
        })
    });
    assert_eq!(result, Ok(()));
    assert_eq!(sleeper.waits(), [70, 30].map(Duration::from_secs));
}

/// A zero `Retry-After` cannot spin: every wait is at least a second.
#[test]
fn a_zero_retry_after_still_makes_progress() {
    let sleeper = RecordingSleeper::new();
    let result = retry_within_window(&sleeper, Duration::from_secs(5), || {
        Ok(Attempt::Transient {
            value: (),
            retry_after: Some(Duration::ZERO),
        })
    });
    assert_eq!(result, Ok(()));
    assert_eq!(sleeper.waits(), [1; 5].map(Duration::from_secs));
}

/// A hard error is never waited on.
#[test]
fn a_hard_error_inside_the_window_is_returned_at_once() {
    let sleeper = RecordingSleeper::new();
    let result: Result<(), GraphError> = retry_within_window(&sleeper, Duration::from_secs(360), || {
        Err(GraphError::ReleaseInvariant {
            detail: "boom".to_owned(),
        })
    });
    assert!(result.is_err());
    assert!(sleeper.waits().is_empty());
}

/// Absent and an unreachable registry are lag inside the window; an exact version or a conflict ends it.
#[test]
fn observing_within_the_window_waits_on_absent_and_unreachable_only() {
    let sleeper = RecordingSleeper::new();
    let answers = std::cell::RefCell::new(vec![
        ProviderObservationV1::Absent,
        ProviderObservationV1::Indeterminate {
            cause: callisto_model::ProviderIndeterminateCause::CommandFailed,
        },
        ProviderObservationV1::Conflict {
            reason: callisto_model::ProviderConflictReason::RegistryVersionYanked,
        },
    ]);
    let result = observe_within_window(&sleeper, Duration::from_secs(360), || {
        Ok(Attempt::Settled(answers.borrow_mut().remove(0)))
    });
    assert_eq!(
        result,
        Ok(ProviderObservationV1::Conflict {
            reason: callisto_model::ProviderConflictReason::RegistryVersionYanked
        })
    );
    assert_eq!(sleeper.waits(), [15, 45].map(Duration::from_secs));
}

/// Records the schedule instead of waiting it out.
pub(crate) struct RecordingSleeper(std::sync::Mutex<Vec<Duration>>);

impl RecordingSleeper {
    pub(crate) fn new() -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }

    pub(crate) fn waits(&self) -> Vec<Duration> {
        self.0.lock().unwrap().clone()
    }
}

impl Sleeper for RecordingSleeper {
    fn sleep(&self, duration: Duration) {
        self.0.lock().unwrap().push(duration);
    }
}

#[test]
fn a_settled_first_attempt_never_sleeps() {
    let sleeper = RecordingSleeper::new();
    let result = retry_observation(&sleeper, || Ok(Attempt::Settled("published")));
    assert_eq!(result, Ok("published"));
    assert!(sleeper.waits().is_empty());
}

#[test]
fn a_transient_answer_is_retried_on_the_exponential_schedule() {
    let sleeper = RecordingSleeper::new();
    let attempts = std::cell::Cell::new(0);
    let result = retry_observation(&sleeper, || {
        attempts.set(attempts.get() + 1);
        Ok(if attempts.get() == 3 {
            Attempt::Settled("published")
        } else {
            Attempt::Transient {
                value: "unknown",
                retry_after: None,
            }
        })
    });
    assert_eq!(result, Ok("published"));
    assert_eq!(attempts.get(), 3);
    assert_eq!(sleeper.waits(), vec![Duration::from_secs(2), Duration::from_secs(4)]);
}

#[test]
fn exhausted_attempts_report_the_last_transient_answer_with_no_trailing_sleep() {
    let sleeper = RecordingSleeper::new();
    let attempts = std::cell::Cell::new(0);
    let result = retry_observation(&sleeper, || {
        attempts.set(attempts.get() + 1);
        Ok(Attempt::Transient {
            value: "unknown",
            retry_after: None,
        })
    });
    assert_eq!(result, Ok("unknown"));
    assert_eq!(attempts.get(), i32::try_from(OBSERVATION_MAX_ATTEMPTS).unwrap());
    assert_eq!(
        sleeper.waits(),
        vec![
            Duration::from_secs(2),
            Duration::from_secs(4),
            Duration::from_secs(8),
            Duration::from_secs(16)
        ]
    );
}

#[test]
fn a_servers_retry_after_replaces_the_schedule_and_is_clamped_to_the_cap() {
    let sleeper = RecordingSleeper::new();
    let attempts = std::cell::Cell::new(0);
    let result = retry_observation(&sleeper, || {
        attempts.set(attempts.get() + 1);
        Ok(match attempts.get() {
            1 => Attempt::Transient {
                value: "unknown",
                retry_after: Some(Duration::from_secs(9)),
            },
            2 => Attempt::Transient {
                value: "unknown",
                retry_after: Some(Duration::from_secs(86_400)),
            },
            _ => Attempt::Settled("published"),
        })
    });
    assert_eq!(result, Ok("published"));
    assert_eq!(
        sleeper.waits(),
        vec![Duration::from_secs(9), OBSERVATION_BACKOFF_CAP],
        "an absurd Retry-After must not park the release for a day"
    );
}

#[test]
fn a_hard_error_is_propagated_without_retrying() {
    let sleeper = RecordingSleeper::new();
    let attempts = std::cell::Cell::new(0);
    let result = retry_observation::<&str>(&sleeper, || {
        attempts.set(attempts.get() + 1);
        Err(GraphError::ReleaseInvariant {
            detail: "hard".to_string(),
        })
    });
    assert!(result.is_err());
    assert_eq!(attempts.get(), 1);
    assert!(sleeper.waits().is_empty());
}
