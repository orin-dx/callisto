//! Registry observation tests.
//!
//! The cargo cases run the *real* `cargo info` through the production
//! observation code, against a hermetic local git registry served over
//! `file://`. Nothing here reaches a network. The remaining cases feed the
//! captured bytes of real `cargo info` and `npm view` runs (see
//! `testing/fixtures/providers/*/PROVENANCE.md`) to the same classifier.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use callisto_model::{
    ArtifactDigest, CommandOutput, CommandRunner, RegistryBindingDigest, RegistryBindingId, RegistryKey,
    ReleaseOperationId, ReleasePackageId, Version, VersionGrammar,
};

use super::super::loopback::fixtures;
use super::super::policy::tests::RecordingSleeper;
use super::*;
use crate::commands::release::binding::PreparedRegistryBinding;

// --------------------------------------------------------------- the fixture

/// The crate the hermetic registry serves, and the one the temporary workspace
/// declares as its own unpublished member.
const CRATE: &str = "core-crate";
/// Served by the registry, not yanked.
const PUBLISHED: &str = "0.1.0";
/// Served by the registry, yanked.
const YANKED: &str = "0.2.0";
/// The temporary workspace member's on-disk version, absent from the registry.
/// Observing it is the D01 regression: without `--registry`, `cargo info`
/// answers from this manifest instead of from the registry.
const LOCAL_ONLY: &str = "0.3.0";

struct CargoFixture {
    /// Holds the index, the downloads and the workspace for the process's life.
    _root: tempfile::TempDir,
    workspace: PathBuf,
}

/// Builds the registry and workspace once per test binary: every `cargo info`
/// against a distinct index URL costs cargo a fresh cached clone, so the cases
/// share one.
fn fixture() -> &'static CargoFixture {
    static FIXTURE: OnceLock<CargoFixture> = OnceLock::new();
    FIXTURE.get_or_init(build_fixture)
}

fn run(program: &str, args: &[&str], cwd: &Path) {
    let output = callisto_fixtures::git::fixture_command(program)
        .args(args)
        .current_dir(cwd)
        .env("COPYFILE_DISABLE", "1")
        .output()
        .unwrap_or_else(|error| panic!("{program} must be runnable: {error}"));
    assert!(
        output.status.success(),
        "{program} {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// One `.crate` file: cargo downloads and checksums it before printing an
/// answer, so it must be a real gzipped tar of a real package directory.
fn crate_file(work: &Path, downloads: &Path, version: &str) -> ArtifactDigest {
    let staging = work.join(format!("stage-{version}"));
    let package = staging.join(format!("{CRATE}-{version}"));
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::write(
        package.join("Cargo.toml"),
        format!("[package]\nname = \"{CRATE}\"\nversion = \"{version}\"\nedition = \"2021\"\n"),
    )
    .unwrap();
    std::fs::write(package.join("src/lib.rs"), "\n").unwrap();
    let target = downloads.join(CRATE).join(version);
    std::fs::create_dir_all(&target).unwrap();
    let archive = target.join("download");
    run(
        "tar",
        &["czf", archive.to_str().unwrap(), &format!("{CRATE}-{version}")],
        &staging,
    );
    ArtifactDigest::from_bytes(std::fs::read(&archive).unwrap())
}

fn build_fixture() -> CargoFixture {
    let root = tempfile::Builder::new()
        .prefix("callisto-cargo-registry-")
        .tempdir()
        .unwrap();
    let base = root.path();
    let index = base.join("index");
    let downloads = base.join("downloads");
    let workspace = base.join("workspace");
    std::fs::create_dir_all(index.join("co/re")).unwrap();
    std::fs::create_dir_all(workspace.join("src")).unwrap();
    std::fs::create_dir_all(workspace.join(".cargo")).unwrap();

    let published = crate_file(base, &downloads, PUBLISHED);
    let yanked = crate_file(base, &downloads, YANKED);
    std::fs::write(
        index.join("config.json"),
        format!(
            "{{\"dl\":\"file://{downloads}\",\"api\":\"file://{downloads}\"}}\n",
            downloads = downloads.display()
        ),
    )
    .unwrap();
    let entry = |version: &str, cksum: &ArtifactDigest, yanked: bool| {
        format!(
            "{{\"name\":\"{CRATE}\",\"vers\":\"{version}\",\"deps\":[],\"cksum\":\"{}\",\"features\":{{}},\"yanked\":{yanked}}}\n",
            cksum.as_str()
        )
    };
    std::fs::write(
        index.join("co/re").join(CRATE),
        format!(
            "{}{}",
            entry(PUBLISHED, &published, false),
            entry(YANKED, &yanked, true)
        ),
    )
    .unwrap();
    // Real crates.io indexes use `master`, not `init_repo`'s `main`, so this fixture
    // stays hand-rolled; background auto-gc/maintenance is still disabled to match.
    run("git", &["init", "-q", "-b", "master", "."], &index);
    run("git", &["config", "gc.auto", "0"], &index);
    run("git", &["config", "maintenance.auto", "false"], &index);
    run("git", &["add", "-A"], &index);
    run(
        "git",
        &[
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "user.name=fixture",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "index",
        ],
        &index,
    );

    // A workspace member with the registry's crate name and a version the
    // registry does not serve.
    std::fs::write(
        workspace.join("Cargo.toml"),
        format!("[package]\nname = \"{CRATE}\"\nversion = \"{LOCAL_ONLY}\"\nedition = \"2021\"\n"),
    )
    .unwrap();
    std::fs::write(workspace.join("src/lib.rs"), "\n").unwrap();
    std::fs::write(
        workspace.join(".cargo/config.toml"),
        format!(
            "[registries.testreg]\nindex = \"file://{index}\"\n\n[registries.unreachable]\nindex = \"file://{missing}\"\n",
            index = index.display(),
            missing = base.join("no-such-index").display(),
        ),
    )
    .unwrap();

    CargoFixture { _root: root, workspace }
}

/// The id of the registry publish for `operation`.
fn operation_id(ecosystem: Ecosystem, operation: &RegistryPublishOperation) -> ReleaseOperationId {
    ReleaseOperationId::registry_publish(
        ReleasePackageId::new(ecosystem, &operation.package_name).unwrap(),
        operation.version.clone(),
        RegistryBindingId::new(operation.registry.key.as_str(), operation.registry.identity.clone()).unwrap(),
    )
}

fn operation(key: &str, package_name: &str, version: &str) -> RegistryPublishOperation {
    RegistryPublishOperation {
        package_dir: PathBuf::from("."),
        package_name: package_name.to_owned(),
        version: Version::parse(version, VersionGrammar::SemVer).unwrap(),
        registry: PreparedRegistryBinding {
            key: RegistryKey(key.to_owned()),
            endpoint: None,
            publish_endpoint: None,
            identity: RegistryBindingDigest::from_normalized_binding(key.as_bytes()),
            confirm_timeout: None,
            publish_timeout: None,
        },
        npm_access: None,
        npm_tag: None,
        by_directory: false,
    }
}

/// Runs one full observation -- real `cargo info` under the production retry
/// policy -- from the fixture workspace root, and reports the waits the policy
/// would have spent.
fn observe_cargo(operation: &RegistryPublishOperation) -> (ProviderObservationV1, Vec<std::time::Duration>) {
    let fixture = fixture();
    let cargo_home = fixture._root.path().join("cargo-home");
    std::fs::create_dir_all(&cargo_home).unwrap();
    let runner = CargoFixtureRunner { cargo_home };
    let sleeper = RecordingSleeper::new();
    let workspace = fixture.workspace.clone();
    let context = ProviderContext::new(&workspace, &runner, None).with_sleeper(&sleeper);
    let observation = registry_observation(adapter_for(Ecosystem::Cargo), &context, operation).unwrap();
    (observation, sleeper.waits())
}

struct CargoFixtureRunner {
    cargo_home: PathBuf,
}

impl CommandRunner for CargoFixtureRunner {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, callisto_model::CommandError> {
        let is_cargo = program == "cargo";
        let binary = if is_cargo {
            std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
        } else {
            program.into()
        };
        let mut command = std::process::Command::new(binary);
        command.args(args).current_dir(cwd);
        if is_cargo {
            command.env("CARGO_HOME", &self.cargo_home);
        }
        let output = command.output().map_err(|error| callisto_model::CommandError::Io {
            program: program.to_owned(),
            message: error.to_string(),
        })?;
        Ok(CommandOutput {
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &std::path::Path,
        stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        callisto_fixtures::git::GitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

fn exact_without_checksum(version: &str) -> ProviderObservationV1 {
    ProviderObservationV1::Exact {
        evidence: ProviderEvidenceV1::RegistryVersion {
            version: Version::parse(version, VersionGrammar::SemVer).unwrap(),
            checksum: None,
            yanked: None,
        },
    }
}

// ------------------------------------------- real cargo against a real index

#[test]
fn a_version_the_registry_serves_is_exact_with_no_checksum_or_yank_claim() {
    let (observation, waits) = observe_cargo(&operation("testreg", CRATE, PUBLISHED));
    assert_eq!(
        observation,
        exact_without_checksum(PUBLISHED),
        "`cargo info` reports neither the index checksum nor the yank flag, so the evidence must claim neither"
    );
    assert!(waits.is_empty(), "a settled answer must not be retried");
}

#[test]
fn a_version_the_registry_does_not_serve_is_absent() {
    let (observation, _) = observe_cargo(&operation("testreg", CRATE, "9.9.9"));
    assert_eq!(observation, ProviderObservationV1::Absent);
}

#[test]
fn a_crate_the_registry_has_never_heard_of_is_absent() {
    let (observation, _) = observe_cargo(&operation("testreg", "core-crate-no-such-crate-zz", "1.0.0"));
    assert_eq!(observation, ProviderObservationV1::Absent);
}

/// Real `cargo info` answers "could not find" for a yanked version exactly as
/// it does for one that never existed, so the observation is `Absent`. That
/// fails closed, not open: the publish that follows is refused by the registry
/// and, since only an `Exact` observation may satisfy an operation, the run
/// ends in `RegistryPublishUnconfirmed` rather than in a receipt.
#[test]
fn a_yanked_version_reads_as_absent_because_cargo_info_cannot_see_yanks() {
    let (observation, _) = observe_cargo(&operation("testreg", CRATE, YANKED));
    assert_eq!(observation, ProviderObservationV1::Absent);
}

/// D01: `cargo info` without `--registry` resolves the local workspace and
/// reports its on-disk version as published. The observation always passes
/// `--registry`, so the member's own version is still absent from the registry.
#[test]
fn a_local_workspace_member_of_the_same_name_is_not_read_as_a_published_version() {
    let (observation, _) = observe_cargo(&operation("testreg", CRATE, LOCAL_ONLY));
    assert_eq!(
        observation,
        ProviderObservationV1::Absent,
        "the local manifest must never decide what the registry holds"
    );
}

#[test]
fn an_unreachable_registry_is_indeterminate_and_never_absent() {
    let (observation, waits) = observe_cargo(&operation("unreachable", CRATE, PUBLISHED));
    assert_eq!(
        observation,
        ProviderObservationV1::Indeterminate {
            cause: ProviderIndeterminateCause::CommandFailed
        },
        "a registry that cannot be reached proves nothing; reading it as an absence would authorize a publish"
    );
    assert_eq!(waits.len(), 4, "the transient answer must exhaust the bounded retry");
}

/// The argv is the whole defence against the local-manifest read, so it is
/// asserted on its own rather than only through its effects.
#[test]
fn the_observation_argv_always_names_a_registry() {
    assert_eq!(
        cargo_info_args("core-crate@0.2.0", "crates-io"),
        [
            "--config",
            "net.retry=0",
            "info",
            "core-crate@0.2.0",
            "--registry",
            "crates-io"
        ]
    );
}

// ------------------------------- captured real bytes fed to the classifier

fn classify(raw: &str, spec: &str, version: &str) -> Attempt<ProviderObservationV1> {
    let captured = fixtures::captured_command(raw);
    let output = CommandOutput {
        exit_code: Some(captured.exit_code),
        stdout: captured.stdout,
        stderr: captured.stderr,
    };
    classify_cargo_info(&output, spec, &Version::parse(version, VersionGrammar::SemVer).unwrap())
}

fn settled_value(attempt: Attempt<ProviderObservationV1>) -> ProviderObservationV1 {
    match attempt {
        Attempt::Settled(observation) => observation,
        other => panic!("expected a settled observation, got {other:?}"),
    }
}

#[test]
fn the_captured_found_run_is_exact_for_the_version_it_names() {
    assert_eq!(
        settled_value(classify(fixtures::CARGO_INFO_FOUND, "serde@1.0.0", "1.0.0")),
        exact_without_checksum("1.0.0")
    );
}

/// The captured found run prints `version: 1.0.0 (latest ...)`; a different
/// requested version must not match that line.
#[test]
fn the_captured_found_run_does_not_satisfy_another_version() {
    assert_eq!(
        classify(fixtures::CARGO_INFO_FOUND, "serde@1.0.229", "1.0.229"),
        Attempt::Transient {
            value: ProviderObservationV1::Indeterminate {
                cause: ProviderIndeterminateCause::MalformedResponse
            },
            retry_after: None
        }
    );
}

#[test]
fn the_captured_absent_unknown_and_yanked_runs_are_all_absent() {
    for (raw, spec, version) in [
        (
            fixtures::CARGO_INFO_ABSENT_VERSION,
            "serde@0.0.0-definitely-not",
            "0.0.0-definitely-not",
        ),
        (
            fixtures::CARGO_INFO_UNKNOWN_CRATE,
            "callisto-model-no-such-crate-zz@1.0.0",
            "1.0.0",
        ),
        (fixtures::CARGO_INFO_YANKED, "chacha20@0.10.1", "0.10.1"),
    ] {
        assert_eq!(
            settled_value(classify(raw, spec, version)),
            ProviderObservationV1::Absent,
            "captured run for {spec} must be absent"
        );
    }
}

/// The captured network failure exits 101 like the three above, so only the
/// exact "could not find" phrase may be read as an absence.
#[test]
fn the_captured_network_failure_is_transient_not_absent() {
    assert_eq!(
        classify(fixtures::CARGO_INFO_NETWORK_FAILURE, "serde@1.0.0", "1.0.0"),
        Attempt::Transient {
            value: ProviderObservationV1::Indeterminate {
                cause: ProviderIndeterminateCause::CommandFailed
            },
            retry_after: None
        }
    );
}

#[test]
fn the_captured_absent_run_of_one_crate_does_not_answer_for_another() {
    assert_eq!(
        classify(fixtures::CARGO_INFO_ABSENT_VERSION, "other-crate@1.0.0", "1.0.0"),
        Attempt::Transient {
            value: ProviderObservationV1::Indeterminate {
                cause: ProviderIndeterminateCause::CommandFailed
            },
            retry_after: None
        },
        "an answer about a different spec proves nothing about this one"
    );
}

/// `npm view` is unchanged, and the captured runs are what its classification
/// is held to.
#[test]
fn the_captured_npm_view_runs_are_exact_and_absent() {
    let found = fixtures::captured_command(fixtures::NPM_VIEW_FOUND);
    assert_eq!(found.exit_code, 0);
    assert_eq!(found.stdout.trim(), "\"1.3.0\"");
    let missing = fixtures::captured_command(fixtures::NPM_VIEW_MISSING);
    assert_eq!(missing.exit_code, 1);
    assert!(
        format!("{}{}", missing.stdout, missing.stderr)
            .to_ascii_lowercase()
            .contains("e404"),
        "the npm absence classifier keys on E404: {missing:?}",
        missing = missing.stderr
    );
}

// ------------------------------------------------ npm view classification

/// Answers every `npm view` with one scripted output.
struct ScriptedNpm(CommandOutput);

impl CommandRunner for ScriptedNpm {
    fn run(&self, program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, callisto_model::CommandError> {
        assert_eq!(program, "npm");
        Ok(self.0.clone())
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

fn npm_output(exit_code: Option<i32>, stdout: &str, stderr: &str) -> CommandOutput {
    CommandOutput {
        exit_code,
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
    }
}

fn captured_npm_output(raw: &str) -> CommandOutput {
    let captured = fixtures::captured_command(raw);
    npm_output(Some(captured.exit_code), &captured.stdout, &captured.stderr)
}

fn observe_npm(output: CommandOutput) -> ProviderObservationV1 {
    let runner = ScriptedNpm(output);
    let sleeper = RecordingSleeper::new();
    let root = std::env::temp_dir();
    let context = ProviderContext::new(&root, &runner, None).with_sleeper(&sleeper);
    let operation = operation("npm", "callisto-no-such-package-zz", "1.0.0");
    registry_observation(adapter_for(Ecosystem::Npm), &context, &operation).unwrap()
}

fn npm_json_error(code: &str, summary: &str) -> String {
    serde_json::json!({ "error": { "code": code, "summary": summary, "detail": "" } }).to_string()
}

fn npm_command_failed() -> ProviderObservationV1 {
    ProviderObservationV1::Indeterminate {
        cause: ProviderIndeterminateCause::CommandFailed,
    }
}

#[test]
fn the_captured_npm_runs_classify_as_exact_and_absent() {
    assert_eq!(
        observe_npm(captured_npm_output(fixtures::NPM_VIEW_FOUND)),
        ProviderObservationV1::Exact {
            evidence: ProviderEvidenceV1::RegistryVersion {
                version: Version::parse("1.0.0", VersionGrammar::SemVer).unwrap(),
                checksum: None,
                yanked: None,
            },
        }
    );
    assert_eq!(
        observe_npm(captured_npm_output(fixtures::NPM_VIEW_MISSING)),
        ProviderObservationV1::Absent
    );
}

/// Answers each `npm view` with the next scripted output, repeating the last one.
struct SequencedNpm(std::sync::Mutex<std::collections::VecDeque<CommandOutput>>);

impl CommandRunner for SequencedNpm {
    fn run(&self, _program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, callisto_model::CommandError> {
        let mut outputs = self.0.lock().unwrap();
        Ok(if outputs.len() > 1 {
            outputs.pop_front().expect("checked non-empty")
        } else {
            outputs.front().expect("a scripted output").clone()
        })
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

/// The waits spent confirming an npm publish whose `npm view` answers are `outputs`, and what the confirmation saw.
fn confirm_npm(
    outputs: Vec<CommandOutput>,
    confirm_timeout: Option<std::time::Duration>,
) -> (ProviderObservationV1, Vec<std::time::Duration>) {
    let runner = SequencedNpm(std::sync::Mutex::new(outputs.into()));
    let sleeper = RecordingSleeper::new();
    let root = std::env::temp_dir();
    let context = ProviderContext::new(&root, &runner, None).with_sleeper(&sleeper);
    let mut operation = operation("npm", "callisto-no-such-package-zz", "1.0.0");
    operation.registry.confirm_timeout = confirm_timeout;
    let observation = confirmed_registry_observation(adapter_for(Ecosystem::Npm), &context, &operation).unwrap();
    (observation, sleeper.waits())
}

/// npm serves a package's document from a cache that can answer stale for minutes after a publish.
#[test]
fn an_npm_version_that_appears_minutes_late_is_confirmed_without_failing_the_run() {
    let missing = captured_npm_output(fixtures::NPM_VIEW_MISSING);
    let found = captured_npm_output(fixtures::NPM_VIEW_FOUND);
    let mut outputs = vec![missing; 3];
    outputs.push(found);
    let (observation, waits) = confirm_npm(outputs, None);
    assert!(
        matches!(observation, ProviderObservationV1::Exact { .. }),
        "{observation:?}"
    );
    let waited: std::time::Duration = waits.iter().sum();
    assert!(waited > std::time::Duration::from_secs(60), "waited {waited:?}");
    assert!(waited < std::time::Duration::from_secs(360), "waited {waited:?}");
}

#[test]
fn an_npm_version_that_never_appears_is_absent_after_the_default_window() {
    let (observation, waits) = confirm_npm(vec![captured_npm_output(fixtures::NPM_VIEW_MISSING)], None);
    assert_eq!(observation, ProviderObservationV1::Absent);
    assert_eq!(
        waits.iter().sum::<std::time::Duration>(),
        std::time::Duration::from_secs(360)
    );
}

#[test]
fn the_repository_a_registry_records_is_read_from_cargo_and_npm_output() {
    let info = "core-crate #lib\nversion: 0.1.0\nlicense: MIT\nrepository: https://github.com/o/r\n";
    assert_eq!(cargo_info_repository(info).as_deref(), Some("https://github.com/o/r"));
    assert_eq!(cargo_info_repository("version: 0.1.0\n"), None);
    assert_eq!(cargo_info_repository("repository:\n"), None);

    assert_eq!(
        npm_view_repository(r#"{"type":"git","url":"git+https://github.com/o/r.git"}"#).as_deref(),
        Some("git+https://github.com/o/r.git")
    );
    assert_eq!(npm_view_repository(r#""o/r""#).as_deref(), Some("o/r"));
    for none in ["", "null", "[]", r#"{"type":"git"}"#, r#""""#] {
        assert_eq!(npm_view_repository(none), None, "{none:?}");
    }
}

/// The query the foreign-repository warning relies on: npm is asked for the version's `repository` and a failed or
/// empty answer reads as "none", never as an error.
#[test]
fn the_npm_adapter_reads_the_repository_a_published_version_names() {
    let read = |output: CommandOutput| {
        let runner = ScriptedNpm(output);
        let root = std::env::temp_dir();
        let context = ProviderContext::new(&root, &runner, None);
        let operation = operation("npm", "callisto-no-such-package-zz", "1.0.0");
        adapter_for(Ecosystem::Npm).repository(&context, &operation)
    };
    assert_eq!(
        read(npm_output(
            Some(0),
            r#"{"type":"git","url":"git+https://github.com/o/r.git"}"#,
            ""
        ))
        .as_deref(),
        Some("git+https://github.com/o/r.git")
    );
    assert_eq!(read(npm_output(Some(0), "", "")), None);
    assert_eq!(read(npm_output(Some(1), "", "npm ERR! code ENOTFOUND\n")), None);
}

#[test]
fn a_publish_command_runs_for_fifteen_minutes_unless_the_registry_sets_a_publish_timeout() {
    let mut op = operation("npm", "demo", "1.0.0");
    assert_eq!(publish_timeout(&op), std::time::Duration::from_secs(900));
    op.registry.publish_timeout = Some(std::time::Duration::from_secs(300));
    assert_eq!(publish_timeout(&op), std::time::Duration::from_secs(300));
}

#[test]
fn a_configured_confirm_timeout_replaces_the_default_window() {
    let window = std::time::Duration::from_secs(90);
    let (observation, waits) = confirm_npm(vec![captured_npm_output(fixtures::NPM_VIEW_MISSING)], Some(window));
    assert_eq!(observation, ProviderObservationV1::Absent);
    assert_eq!(waits.iter().sum::<std::time::Duration>(), window);
}

/// An unreachable registry is waited on within the window too, then reported as unknown rather than absent.
#[test]
fn an_npm_registry_that_cannot_be_reached_is_retried_within_the_window() {
    let (observation, waits) = confirm_npm(vec![npm_output(Some(1), "", "npm ERR! code ENOTFOUND\n")], None);
    assert_eq!(observation, npm_command_failed());
    assert_eq!(
        waits.iter().sum::<std::time::Duration>(),
        std::time::Duration::from_secs(360)
    );
}

#[test]
fn a_json_e404_error_is_absent() {
    assert_eq!(
        observe_npm(npm_output(
            Some(1),
            &npm_json_error("E404", "No match found for version 9.9.9"),
            ""
        )),
        ProviderObservationV1::Absent
    );
}

/// npm 8 prints no JSON body for `npm view --json` on failure; its error code is only the `code` line on stderr.
#[test]
fn an_npm_8_missing_version_is_absent_through_its_stderr_code_line() {
    let stderr = "npm ERR! code E404\nnpm ERR! 404 No match found for version 9.9.9\nnpm ERR! 404 \nnpm ERR! 404  'left-pad@9.9.9' is not in this registry.\n";
    assert_eq!(
        observe_npm(npm_output(Some(1), "", stderr)),
        ProviderObservationV1::Absent
    );
    let newer = "npm error code E404\nnpm error 404 No match found for version 9.9.9\n";
    assert_eq!(
        observe_npm(npm_output(Some(1), "", newer)),
        ProviderObservationV1::Absent
    );
}

/// The stderr fallback reads only the `code` line, never the free text around it.
#[test]
fn a_stderr_error_that_is_not_the_not_found_code_line_is_indeterminate() {
    for stderr in [
        "npm ERR! code E401\nnpm ERR! 404 This looks like a not found but is not the code\n",
        "npm error code E503\nnpm error E404 mentioned in a proxy message\n",
        "npm ERR! code E4040\n",
        "npm ERR! 404 No match found for version 9.9.9\n",
        "something failed with E404 somewhere\n",
        "",
    ] {
        assert_eq!(
            observe_npm(npm_output(Some(1), "", stderr)),
            npm_command_failed(),
            "stderr {stderr:?} must not read as absent"
        );
    }
}

/// A JSON error body on stdout is authoritative over stderr.
#[test]
fn a_json_error_code_wins_over_a_conflicting_stderr_code() {
    assert_eq!(
        observe_npm(npm_output(
            Some(1),
            &npm_json_error("E401", "unauthorized"),
            "npm error code E404\n"
        )),
        npm_command_failed()
    );
}

/// Only the registry's own "not found" proves absence: credentials, rate limits, outages and an unreachable host
/// prove nothing, and an `ETARGET` is `npm install`'s code, not an answer `npm view` gives.
#[test]
fn any_other_json_error_code_is_indeterminate() {
    for code in [
        "E401",
        "E403",
        "E429",
        "E500",
        "E503",
        "ETARGET",
        "ECONNREFUSED",
        "EAI_AGAIN",
        "ETIMEDOUT",
        "e404",
        "E4040",
        "",
    ] {
        assert_eq!(
            observe_npm(npm_output(Some(1), &npm_json_error(code, "failed"), "")),
            npm_command_failed(),
            "npm error code {code:?} must not read as absent"
        );
    }
}

/// The code field decides, not words inside the summary: an outage that quotes a 404 or a version message is not
/// an absence.
#[test]
fn free_text_that_mentions_a_not_found_answer_is_not_absent() {
    for summary in [
        "E404 returned by an upstream proxy",
        "No matching version found for callisto-no-such-package-zz@1.0.0",
        "'x@1.0.0' is not in this registry",
        "etarget",
    ] {
        assert_eq!(
            observe_npm(npm_output(Some(1), &npm_json_error("E503", summary), "")),
            npm_command_failed(),
            "summary {summary:?} must not read as absent"
        );
    }
}

#[test]
fn a_non_json_failure_is_indeterminate_even_when_it_mentions_e404() {
    for (stdout, stderr) in [
        (
            "",
            "npm error code ETARGET\nnpm error notarget No matching version found\n",
        ),
        ("<html>404 Not Found</html>", ""),
        ("", ""),
        ("{", "npm error code E404\n"),
        ("{\"error\":\"E404\"}", ""),
        ("{\"error\":{}}", ""),
        ("[]", ""),
        ("null", ""),
    ] {
        assert_eq!(
            observe_npm(npm_output(Some(1), stdout, stderr)),
            npm_command_failed(),
            "stdout {stdout:?} stderr {stderr:?} must not read as absent"
        );
    }
}

/// npm 11 answers a missing version with an E404 error and exit 1; an empty success proves nothing.
#[test]
fn a_successful_exit_with_no_output_is_indeterminate_not_absent() {
    assert_eq!(
        observe_npm(npm_output(Some(0), "", "")),
        ProviderObservationV1::Indeterminate {
            cause: ProviderIndeterminateCause::MalformedResponse
        }
    );
    assert_eq!(
        observe_npm(npm_output(Some(0), "  \n", "npm error code E404\n")),
        ProviderObservationV1::Indeterminate {
            cause: ProviderIndeterminateCause::MalformedResponse
        }
    );
}

// --------------------------------------- captured real pypi bytes: registry

fn pep440(version: &str) -> Version {
    Version::parse(version, VersionGrammar::Pep440).unwrap()
}

fn curl_output(raw: &str) -> CommandOutput {
    CommandOutput {
        exit_code: Some(0),
        stdout: raw.to_owned(),
        stderr: String::new(),
    }
}

fn exact_pypi(version: &str) -> ProviderObservationV1 {
    ProviderObservationV1::Exact {
        evidence: ProviderEvidenceV1::RegistryVersion {
            version: pep440(version),
            checksum: None,
            yanked: Some(false),
        },
    }
}

#[test]
fn the_captured_pypi_found_run_is_exact_for_the_version_it_names() {
    assert_eq!(
        settled_value(classify_pypi_simple(
            &curl_output(fixtures::PYPI_SIMPLE_FOUND),
            &pep440("2.3.0")
        )),
        exact_pypi("2.3.0")
    );
}

#[test]
fn the_captured_pypi_found_run_does_not_satisfy_an_unpublished_version() {
    assert_eq!(
        settled_value(classify_pypi_simple(
            &curl_output(fixtures::PYPI_SIMPLE_FOUND),
            &pep440("9.9.9")
        )),
        ProviderObservationV1::Absent
    );
}

/// PyPI yanks every file of a release together, but the classifier checks the
/// matched file(s) rather than assuming that -- either way this must fail
/// closed: a yanked version is not the version this intent authorized.
#[test]
fn the_captured_yanked_run_reads_as_absent_not_exact() {
    assert_eq!(
        settled_value(classify_pypi_simple(
            &curl_output(fixtures::PYPI_SIMPLE_YANKED),
            &pep440("1.1.0")
        )),
        ProviderObservationV1::Absent,
        "a yanked release must fail closed, not report the version as published"
    );
}

#[test]
fn the_captured_yanked_runs_index_still_answers_exact_for_an_unyanked_sibling_version() {
    assert_eq!(
        settled_value(classify_pypi_simple(
            &curl_output(fixtures::PYPI_SIMPLE_YANKED),
            &pep440("1.2.0")
        )),
        exact_pypi("1.2.0"),
        "one yanked release must not poison observation of another version in the same index"
    );
}

/// Also exercises a legacy `.zip` sdist and a PEP 440 dev-release filename
/// (`pluggy-0.4.0.zip`, `pluggy-1.0.0.dev0*`), both served by this fixture.
#[test]
fn the_captured_yanked_runs_index_reads_a_dev_release_and_a_legacy_zip_sdist() {
    assert_eq!(
        settled_value(classify_pypi_simple(
            &curl_output(fixtures::PYPI_SIMPLE_YANKED),
            &pep440("0.4.0")
        )),
        exact_pypi("0.4.0")
    );
    assert_eq!(
        settled_value(classify_pypi_simple(
            &curl_output(fixtures::PYPI_SIMPLE_YANKED),
            &pep440("1.0.0.dev0")
        )),
        exact_pypi("1.0.0.dev0")
    );
}

#[test]
fn the_captured_pypi_absent_run_is_absent() {
    assert_eq!(
        settled_value(classify_pypi_simple(
            &curl_output(fixtures::PYPI_SIMPLE_ABSENT),
            &pep440("1.0.0")
        )),
        ProviderObservationV1::Absent
    );
}

#[test]
fn a_curl_transport_failure_with_no_parseable_response_is_transient_command_failed() {
    let output = CommandOutput {
        exit_code: Some(6),
        stdout: String::new(),
        stderr: "curl: (6) Could not resolve host: pypi.org".to_owned(),
    };
    assert_eq!(
        classify_pypi_simple(&output, &pep440("1.0.0")),
        Attempt::Transient {
            value: ProviderObservationV1::Indeterminate {
                cause: ProviderIndeterminateCause::CommandFailed
            },
            retry_after: None
        }
    );
}

#[test]
fn an_unexpected_status_is_transient_and_names_the_status() {
    let output = curl_output("HTTP/1.1 500 Internal Server Error\r\ncontent-type: text/plain\r\n\r\noops");
    assert_eq!(
        classify_pypi_simple(&output, &pep440("1.0.0")),
        Attempt::Transient {
            value: ProviderObservationV1::Indeterminate {
                cause: ProviderIndeterminateCause::ProviderStatus { status: 500 }
            },
            retry_after: None
        }
    );
}

/// PyPI shares GitHub's status-based classifier: a 429 retries on the server's own `Retry-After`, not a fixed backoff.
#[test]
fn a_rate_limited_pypi_response_retries_on_its_own_retry_after() {
    let output = curl_output("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\n\r\nslow down");
    assert_eq!(
        classify_pypi_simple(&output, &pep440("1.0.0")),
        Attempt::Transient {
            value: ProviderObservationV1::Indeterminate {
                cause: ProviderIndeterminateCause::ProviderStatus { status: 429 }
            },
            retry_after: Some(std::time::Duration::from_secs(30))
        }
    );
}

/// A plain 401 is not a rate limit and cannot resolve by retrying, so it settles immediately instead of retrying.
#[test]
fn a_permanent_401_settles_instead_of_retrying() {
    let output = curl_output("HTTP/1.1 401 Unauthorized\r\ncontent-type: text/plain\r\n\r\nno auth");
    assert_eq!(
        classify_pypi_simple(&output, &pep440("1.0.0")),
        Attempt::Settled(ProviderObservationV1::Indeterminate {
            cause: ProviderIndeterminateCause::ProviderStatus { status: 401 }
        })
    );
}

/// Regression: a `curl` call that times out once must retry, not hand `CommandError::TimedOut` straight to `?`.
#[test]
fn a_timed_out_curl_call_retries_and_settles() {
    struct FlakyCurl(std::sync::Mutex<std::collections::VecDeque<Result<CommandOutput, callisto_model::CommandError>>>);
    impl callisto_model::CommandRunner for FlakyCurl {
        fn run(
            &self,
            program: &str,
            _args: &[&str],
            _cwd: &std::path::Path,
        ) -> Result<CommandOutput, callisto_model::CommandError> {
            assert_eq!(program, "curl");
            self.0.lock().unwrap().pop_front().expect("script exhausted")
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
    let runner = FlakyCurl(std::sync::Mutex::new(
        vec![
            Err(callisto_model::CommandError::TimedOut {
                program: "curl".to_owned(),
                seconds: 300,
            }),
            Ok(curl_output(fixtures::PYPI_SIMPLE_ABSENT)),
        ]
        .into(),
    ));
    let sleeper = super::super::policy::tests::RecordingSleeper::new();
    let root = std::env::temp_dir();
    let context = ProviderContext::new(&root, &runner, None).with_sleeper(&sleeper);
    let operation = RegistryPublishOperation {
        package_dir: PathBuf::from("."),
        package_name: "left-pad".to_owned(),
        version: pep440("1.0.0"),
        registry: PreparedRegistryBinding {
            key: RegistryKey("pypi".to_owned()),
            endpoint: None,
            publish_endpoint: None,
            identity: RegistryBindingDigest::from_normalized_binding(b"pypi"),
            confirm_timeout: None,
            publish_timeout: None,
        },
        npm_access: None,
        npm_tag: None,
        by_directory: false,
    };
    let result = policy::retry_observation(context.sleeper(), || PypiRegistry.observe_once(&context, &operation));
    assert_eq!(result, Ok(ProviderObservationV1::Absent));
    assert_eq!(sleeper.waits(), vec![std::time::Duration::from_secs(2)]);
}

/// A private index that ignores `Accept` and serves its legacy HTML page
/// fails the JSON parse and must not be misread as an answer either way.
#[test]
fn a_private_index_serving_html_instead_of_json_is_transient_malformed_response() {
    let output = curl_output("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\n\r\n<html><body>not json</body></html>");
    assert_eq!(
        classify_pypi_simple(&output, &pep440("1.0.0")),
        Attempt::Transient {
            value: ProviderObservationV1::Indeterminate {
                cause: ProviderIndeterminateCause::MalformedResponse
            },
            retry_after: None
        }
    );
}

#[test]
fn simple_file_version_reads_wheels_sdists_and_legacy_zips() {
    assert_eq!(
        pypi_simple_file_version("iniconfig-2.3.0-py3-none-any.whl"),
        Some("2.3.0")
    );
    assert_eq!(pypi_simple_file_version("iniconfig-2.3.0.tar.gz"), Some("2.3.0"));
    assert_eq!(pypi_simple_file_version("pluggy-0.4.0.zip"), Some("0.4.0"));
    assert_eq!(
        pypi_simple_file_version("pluggy-1.0.0.dev0-py2.py3-none-any.whl"),
        Some("1.0.0.dev0")
    );
    assert_eq!(
        pypi_simple_file_version("my-package-1.0.0.tar.gz"),
        Some("1.0.0"),
        "a PEP 440 version never contains a hyphen, so the last `-` is always the name/version boundary"
    );
    assert_eq!(
        pypi_simple_file_version("iniconfig-2.3.0.egg"),
        None,
        "an unrecognized extension must not be guessed at"
    );
}

#[test]
fn the_simple_index_url_uses_the_default_endpoint_and_the_normalized_project_name() {
    assert_eq!(
        pypi_simple_index_url(None, "My.Package"),
        "https://pypi.org/simple/my-package/"
    );
    assert_eq!(
        pypi_simple_index_url(Some("https://pypi.example.com/simple"), "My.Package"),
        "https://pypi.example.com/simple/my-package/"
    );
}

// ----------------------------------------------------- adapter capabilities

/// Records every command and answers success, so a publish argv can be read back.
struct RecordingRunner(std::sync::Mutex<Vec<(String, Vec<String>, PathBuf)>>);

impl callisto_model::CommandRunner for RecordingRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.0.lock().unwrap().push((
            program.to_owned(),
            args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd.to_path_buf(),
        ));
        Ok(callisto_model::CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    fn run_with_timeout_publisher(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _timeout: std::time::Duration,
        _env: &[(&str, &str)],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.run(program, args, cwd)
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

struct EnvironmentFilterRunner(std::sync::Mutex<Vec<String>>);

impl callisto_model::CommandRunner for EnvironmentFilterRunner {
    fn run(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        Ok(callisto_model::CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    fn run_with_timeout_env_filtered(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
        _timeout: std::time::Duration,
        removed: &[&str],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        *self.0.lock().unwrap() = removed.iter().map(|name| (*name).to_owned()).collect();
        self.run("", &[], Path::new(""))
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

#[test]
fn python_build_removes_every_release_credential_from_its_environment() {
    let root = tempfile::tempdir().unwrap();
    let runner = EnvironmentFilterRunner(std::sync::Mutex::new(Vec::new()));
    let context = ProviderContext::new(root.path(), &runner, None);
    let argv = registry_argv::Argv {
        program: "python3".to_owned(),
        args: vec!["-m".to_owned(), "build".to_owned()],
        cwd: root.path().to_path_buf(),
    };

    assert!(run_build_argv(&context, &argv).unwrap().success());
    assert_eq!(
        runner.0.lock().unwrap().as_slice(),
        callisto_model::CredentialPolicy::build_withheld()
    );
    assert!(runner
        .0
        .lock()
        .unwrap()
        .contains(&"CALLISTO_PUBLISH_NPM_CONFIG".to_owned()));
    assert!(runner.0.lock().unwrap().contains(&"NPM_CONFIG_USERCONFIG".to_owned()));
}

#[test]
fn npm_view_args_carry_the_userconfig_only_when_there_is_one() {
    let with_config = npm_view_args(
        "pkg@1.0.0",
        false,
        Some("https://registry.example/"),
        Some("/tmp/npmrc"),
    );
    assert_eq!(
        with_config,
        [
            "view",
            "pkg@1.0.0",
            "--json",
            "--fetch-retries=0",
            "--registry",
            "https://registry.example/",
            "--userconfig",
            "/tmp/npmrc"
        ]
    );
    assert_eq!(
        npm_view_args("pkg@1.0.0", true, None, None),
        ["view", "pkg@1.0.0", "repository", "--json", "--fetch-retries=0"]
    );
}

// The variable is process-wide: the npm tests that publish clear it through `temp_env` so this one cannot leak into them.
#[test]
fn the_confirmation_and_repository_lookups_pass_the_publish_config_to_npm_view() {
    let root = tempfile::tempdir().unwrap();
    let adapter = adapter_for(Ecosystem::Npm);
    let operation = operation("npm", "pkg", "1.0.0");
    let view_calls = |config: Option<&str>| {
        temp_env::with_var("CALLISTO_PUBLISH_NPM_CONFIG", config, || {
            let runner = RecordingRunner(std::sync::Mutex::new(Vec::new()));
            let context = ProviderContext::new(root.path(), &runner, None);
            adapter.observe_once(&context, &operation).unwrap();
            adapter.repository(&context, &operation);
            let calls = runner.0.lock().unwrap().clone();
            calls.into_iter().map(|(_, args, _)| args).collect::<Vec<_>>()
        })
    };

    let with_config = view_calls(Some("/tmp/npmrc"));
    assert_eq!(with_config.len(), 2, "{with_config:?}");
    for args in &with_config {
        assert!(
            args.windows(2).any(|pair| pair == ["--userconfig", "/tmp/npmrc"]),
            "{args:?}"
        );
    }
    for args in view_calls(None) {
        assert!(!args.contains(&"--userconfig".to_owned()), "{args:?}");
    }
}

/// A fixed environment for resolving a publisher's credentials.
struct FakeEnv(&'static [(&'static str, &'static str)]);

impl CredentialEnv for FakeEnv {
    fn var(&self, name: &str) -> Option<String> {
        self.0
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_owned())
            .filter(|value| !value.is_empty())
    }

    fn vars(&self) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
        self.0
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()))
            .collect()
    }
}

/// The environment `ecosystem`'s publish child gets for a publish to `registry` under `vars`.
fn publisher_env(
    ecosystem: Ecosystem,
    registry: &str,
    vars: &'static [(&'static str, &'static str)],
) -> Vec<(String, String)> {
    adapter_for(ecosystem).publisher_environment(&operation(registry, "demo", "1.0.0"), &FakeEnv(vars))
}

fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn npm_publisher_environment_maps_only_the_token_and_the_publish_config() {
    let vars = &[
        ("NPM_TOKEN", "npm-secret"),
        ("CALLISTO_PUBLISH_NPM_CONFIG", "/tmp/npmrc"),
        ("UV_PUBLISH_TOKEN", "pypi-secret"),
        ("CARGO_REGISTRY_TOKEN", "crates-io-secret"),
    ];
    assert_eq!(
        publisher_env(Ecosystem::Npm, "npm", vars),
        owned(&[("NPM_TOKEN", "npm-secret"), ("NPM_CONFIG_USERCONFIG", "/tmp/npmrc")])
    );
    assert_eq!(
        publisher_env(Ecosystem::Npm, "npm", &[("CALLISTO_PUBLISH_NPM_CONFIG", "/tmp/npmrc")]),
        owned(&[("NPM_CONFIG_USERCONFIG", "/tmp/npmrc")])
    );
    assert!(publisher_env(Ecosystem::Npm, "npm", &[("NPM_TOKEN", "")]).is_empty());
}

/// `uv publish` gets its token or username and password, and the OIDC request for trusted publishing; nothing else.
#[test]
fn pypi_publisher_environment_hands_uv_its_credentials_and_oidc_only() {
    let all = publisher_env(
        Ecosystem::Pypi,
        "pypi",
        &[
            ("UV_PUBLISH_TOKEN", "pypi-secret"),
            ("UV_PUBLISH_USERNAME", "user"),
            ("UV_PUBLISH_PASSWORD", "pass"),
            ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "oidc"),
            ("ACTIONS_ID_TOKEN_REQUEST_URL", "https://oidc.example"),
            ("TWINE_PASSWORD", "legacy"),
            ("NPM_TOKEN", "npm-secret"),
        ],
    );
    assert_eq!(
        all,
        owned(&[
            ("UV_PUBLISH_TOKEN", "pypi-secret"),
            ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "oidc"),
            ("ACTIONS_ID_TOKEN_REQUEST_URL", "https://oidc.example"),
        ]),
        "a token wins over a username and password, which uv refuses beside it"
    );
    let basic = publisher_env(
        Ecosystem::Pypi,
        "pypi",
        &[
            ("UV_PUBLISH_TOKEN", ""),
            ("UV_PUBLISH_USERNAME", "user"),
            ("UV_PUBLISH_PASSWORD", "pass"),
        ],
    );
    assert_eq!(
        basic,
        owned(&[("UV_PUBLISH_USERNAME", "user"), ("UV_PUBLISH_PASSWORD", "pass")])
    );
    assert_eq!(
        publisher_env(Ecosystem::Pypi, "pypi", &[("UV_PUBLISH_PASSWORD", "pass")]),
        owned(&[("UV_PUBLISH_PASSWORD", "pass")])
    );
    assert!(publisher_env(Ecosystem::Pypi, "pypi", &[("UV_PUBLISH_TOKEN", "")]).is_empty());
}

#[test]
fn the_default_window_covers_npms_five_minute_cache() {
    assert!(adapter_for(Ecosystem::Npm).visibility_window() > Duration::from_secs(300));
    assert!(adapter_for(Ecosystem::Pypi).visibility_window() > Duration::from_secs(300));
    assert!(adapter_for(Ecosystem::Cargo).visibility_window() >= Duration::from_secs(60));
}

/// The staged name of `name`'s tarball at 1.0.0.
fn staged(name: &str) -> String {
    callisto_model::npm_tarball_filename(name, &Version::parse("1.0.0", VersionGrammar::SemVer).unwrap())
}

/// Records every command, answers success, and writes the tarball a pack names into its destination as the real tools
/// do. Commands run with credentials removed are listed apart.
struct PackingRunner {
    tarball: String,
    package_json: String,
    calls: std::sync::Mutex<Vec<(String, Vec<String>, PathBuf)>>,
    credential_free: std::sync::Mutex<Vec<String>>,
}

impl PackingRunner {
    fn new(tarball: &str, name: &str, version: &str) -> Self {
        Self {
            tarball: tarball.to_owned(),
            package_json: format!("{{\"name\":\"{name}\",\"version\":\"{version}\"}}"),
            calls: std::sync::Mutex::new(Vec::new()),
            credential_free: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Every command but the `tar` read of the tarball's manifest.
    fn calls(&self) -> Vec<(String, Vec<String>, PathBuf)> {
        let mut calls = self.calls.lock().unwrap().clone();
        calls.retain(|(program, ..)| program != "tar");
        calls
    }

    fn credential_free(&self) -> Vec<String> {
        self.credential_free.lock().unwrap().clone()
    }
}

impl callisto_model::CommandRunner for PackingRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.calls.lock().unwrap().push((
            program.to_owned(),
            args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd.to_path_buf(),
        ));
        if program == "tar" {
            return Ok(callisto_model::CommandOutput {
                exit_code: Some(0),
                stdout: self.package_json.clone(),
                stderr: String::new(),
            });
        }
        let destination = args.windows(2).find_map(|pair| match pair[0] {
            "--pack-destination" | "--destination" => Some(PathBuf::from(pair[1])),
            "--out" => Path::new(pair[1]).parent().map(Path::to_path_buf),
            _ => None,
        });
        if let Some(destination) = destination {
            std::fs::write(destination.join(&self.tarball), b"tarball").unwrap();
        }
        Ok(callisto_model::CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    fn run_with_timeout_env_filtered(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _timeout: std::time::Duration,
        _removed: &[&str],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.credential_free.lock().unwrap().push(program.to_owned());
        self.run(program, args, cwd)
    }

    fn run_with_timeout_publisher(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _timeout: std::time::Duration,
        _env: &[(&str, &str)],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.run(program, args, cwd)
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

/// A platform package outside the workspace globs cannot be packed by name, so `npm` packs it by path, even in a pnpm
/// workspace; the owner is a member and keeps its package manager. Without a manifest the tarball is packed here with
/// credentials removed, then published by path with scripts off.
#[test]
fn a_platform_package_is_packed_by_directory_with_npm_and_published_as_a_tarball() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("pnpm-lock.yaml"), "").unwrap();
        let runner = PackingRunner::new("s-cli-linux-x64-gnu-1.0.0.tgz", "@s/cli-linux-x64-gnu", "1.0.0");
        let context = ProviderContext::new(root.path(), &runner, None);
        let mut platform = operation("npm", "@s/cli-linux-x64-gnu", "1.0.0");
        platform.package_dir = PathBuf::from("packages/cli/npm/linux-x64-gnu");
        platform.npm_access = Some(callisto_model::NpmAccess::Public);
        platform.by_directory = true;

        adapter_for(Ecosystem::Npm)
            .publish(&context, &operation_id(Ecosystem::Npm, &platform), &platform, None)
            .unwrap();
        let calls = runner.calls();
        let (pack, publish) = (&calls[0], &calls[1]);
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(pack.0, "npm");
        assert_eq!(pack.1[..2], ["pack", "--pack-destination"]);
        assert_eq!(pack.2, root.path().join("packages/cli/npm/linux-x64-gnu"));
        assert_eq!(
            runner.credential_free(),
            ["npm"],
            "only the pack runs without credentials"
        );
        assert_eq!(publish.0, "npm");
        assert_eq!(publish.1[0], "publish");
        assert!(publish.1[1].ends_with(&staged("@s/cli-linux-x64-gnu")), "{publish:?}");
        assert_eq!(publish.1[2..], ["--ignore-scripts", "--access", "public"]);
        assert_eq!(publish.2, root.path().to_path_buf());

        // The owner is a workspace member and packs with its package manager.
        let runner = PackingRunner::new("s-cli-1.0.0.tgz", "@s/cli", "1.0.0");
        let context = ProviderContext::new(root.path(), &runner, None);
        let owner = operation("npm", "@s/cli", "1.0.0");
        adapter_for(Ecosystem::Npm)
            .publish(&context, &operation_id(Ecosystem::Npm, &owner), &owner, None)
            .unwrap();
        assert_eq!(runner.calls()[0].0, "pnpm");
        assert_eq!(runner.calls()[1].0, "npm", "every package publishes with npm");
    });
}

/// The tarball must be this package at this version: a right name at another version, or the reverse, is not it.
#[test]
fn a_tarball_whose_manifest_differs_from_the_plan_in_name_or_version_alone_is_rejected() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        for (name, version) in [("pkg", "2.0.0"), ("other", "1.0.0")] {
            let runner = PackingRunner::new("pkg-1.0.0.tgz", name, version);
            let context = ProviderContext::new(root.path(), &runner, None);
            let package = operation("npm", "pkg", "1.0.0");
            let out = tempfile::tempdir().unwrap();
            let error = NpmRegistry::pack_into(&context, &package, out.path()).unwrap_err();
            assert!(
                matches!(error, GraphError::BuildOutputIncomplete { tool: "npm pack", .. }),
                "{name} {version}: {error:?}"
            );
            assert!(!out.path().join("pkg-1.0.0.tgz").exists());
        }
    });
}

/// A manager's own file name is not trusted: the manifest inside decides, so a tool that names a scoped package its own
/// way still yields the planned tarball.
#[test]
fn a_tarball_the_manager_named_its_own_way_is_accepted_when_its_manifest_matches_the_plan() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("yarn.lock"), "").unwrap();
        let runner = PackingRunner::new("package.tgz", "@s/lib", "1.0.0");
        let context = ProviderContext::new(root.path(), &runner, None);
        let package = operation("npm", "@s/lib", "1.0.0");
        let out = tempfile::tempdir().unwrap();
        let tarball = NpmRegistry::pack_into(&context, &package, out.path()).unwrap();
        assert_eq!(tarball, out.path().join(staged("@s/lib")));
    });
}

/// A package whose pack names a different file is not the package the intent authorized, so nothing is published.
#[test]
fn a_pack_that_writes_another_tarball_than_the_planned_one_publishes_nothing() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        let runner = PackingRunner::new("other-9.9.9.tgz", "other", "9.9.9");
        let context = ProviderContext::new(root.path(), &runner, None);
        let package = operation("npm", "pkg", "1.0.0");
        let error = adapter_for(Ecosystem::Npm)
            .publish(&context, &operation_id(Ecosystem::Npm, &package), &package, None)
            .unwrap_err();
        assert!(
            matches!(error, GraphError::BuildOutputIncomplete { tool: "npm pack", .. }),
            "{error:?}"
        );
        assert!(runner.calls().iter().all(|(_, args, _)| args[0] != "publish"));
    });
}

/// The sealed tarball is the only thing published: nothing is packed in the credentialed job, so the package's scripts
/// never run beside the registry token.
#[test]
fn a_sealed_tarball_is_published_without_packing() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        let runner = PackingRunner::new("unused.tgz", "pkg", "1.0.0");
        let context = ProviderContext::new(root.path(), &runner, None);
        let package = operation("npm", "@s/cli", "1.0.0");
        let sealed = SealedNpm::new("npm/@s/cli", &[(staged("@s/cli").as_str(), "sealed bytes")]);
        let artifacts = sealed.verified();

        adapter_for(Ecosystem::Npm)
            .publish(
                &context,
                &operation_id(Ecosystem::Npm, &package),
                &package,
                Some(&artifacts),
            )
            .unwrap();
        let calls = runner.calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(runner.credential_free().is_empty());
        assert_eq!(calls[0].1[0], "publish");
        assert_eq!(
            calls[0].1[1],
            sealed.dir.path().join(staged("@s/cli")).to_string_lossy()
        );
        assert!(calls[0].1.contains(&"--ignore-scripts".to_owned()), "{calls:?}");
    });
}

/// The CI executor follows a credential-free pack job: with no manifest at all it packs nothing itself, and a local
/// run, which has no job before it, still packs in place.
#[test]
fn the_ci_route_without_a_manifest_refuses_to_pack_and_the_local_route_packs() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        let package = operation("npm", "pkg", "1.0.0");
        let adapter = adapter_for(Ecosystem::Npm);

        let runner = PackingRunner::new("pkg-1.0.0.tgz", "pkg", "1.0.0");
        let ci = ProviderContext::new(root.path(), &runner, None).with_route(PublishRoute::Ci);
        let error = adapter
            .publish(&ci, &operation_id(Ecosystem::Npm, &package), &package, None)
            .unwrap_err();
        assert!(
            matches!(
                error,
                GraphError::BuildOutputIncomplete {
                    tool: "artifact manifest",
                    ..
                }
            ),
            "{error:?}"
        );
        assert!(runner.calls().is_empty(), "{:?}", runner.calls());

        let local = ProviderContext::new(root.path(), &runner, None).with_route(PublishRoute::Local);
        adapter
            .publish(&local, &operation_id(Ecosystem::Npm, &package), &package, None)
            .unwrap();
        assert_eq!(runner.calls().len(), 2, "pack then publish");
    });
}

/// A crate the CI route publishes was compiled by the credential-free `cargo package`; a local publish verifies itself.
#[test]
fn a_cargo_publish_skips_verification_only_on_the_ci_route() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"2.0.0\"\n",
    )
    .unwrap();
    for (route, skipped) in [(PublishRoute::Ci, true), (PublishRoute::Local, false)] {
        let runner = RecordingRunner(std::sync::Mutex::new(Vec::new()));
        let context = ProviderContext::new(root.path(), &runner, None).with_route(route);
        let publish = operation(RegistryKey::CRATES_IO, "demo", "2.0.0");
        adapter_for(Ecosystem::Cargo)
            .publish(&context, &operation_id(Ecosystem::Cargo, &publish), &publish, None)
            .unwrap();
        let args = runner.0.lock().unwrap()[0].1.clone();
        assert_eq!(args.contains(&"--no-verify".to_owned()), skipped, "{route:?}: {args:?}");
    }
}

/// A manifest that does not seal the package means the pack job did not run: packing here would run `prepack` beside
/// the registry token, so nothing runs.
#[test]
fn a_manifest_that_seals_no_tarball_for_the_package_is_refused_without_running_anything() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        let runner = PackingRunner::new("pkg-1.0.0.tgz", "pkg", "1.0.0");
        let context = ProviderContext::new(root.path(), &runner, None);
        let package = operation("npm", "pkg", "1.0.0");
        let sealed = SealedNpm::new("npm/other", &[("other-1.0.0.tgz", "bytes")]);
        let artifacts = sealed.verified();
        let error = adapter_for(Ecosystem::Npm)
            .publish(
                &context,
                &operation_id(Ecosystem::Npm, &package),
                &package,
                Some(&artifacts),
            )
            .unwrap_err();
        assert!(
            matches!(
                error,
                GraphError::BuildOutputIncomplete {
                    tool: "artifact manifest",
                    ..
                }
            ),
            "{error:?}"
        );
        assert!(runner.calls().is_empty(), "{:?}", runner.calls());
    });
}

/// Verification happened when the run started; the publish must not trust it blindly.
#[cfg(unix)]
#[test]
fn a_sealed_tarball_swapped_after_verification_is_not_published() {
    use crate::commands::release_test_support::ArtifactSwap;
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        for swap in ArtifactSwap::ALL {
            let root = tempfile::tempdir().unwrap();
            let runner = PackingRunner::new("unused.tgz", "pkg", "1.0.0");
            let context = ProviderContext::new(root.path(), &runner, None);
            let package = operation("npm", "pkg", "1.0.0");
            let sealed = SealedNpm::new("npm/pkg", &[("pkg-1.0.0.tgz", "sealed bytes")]);
            let artifacts = sealed.verified();
            let _swapped = swap.apply(&sealed.dir.path().join("pkg-1.0.0.tgz"), b"sealed bytes");
            let error = adapter_for(Ecosystem::Npm)
                .publish(
                    &context,
                    &operation_id(Ecosystem::Npm, &package),
                    &package,
                    Some(&artifacts),
                )
                .unwrap_err();
            assert!(swap.is_refusal(&error), "{swap:?}: {error:?}");
            assert!(runner.calls().is_empty(), "{swap:?}");
        }
    });
}

/// A pack output directory and the manifest sealing it.
struct SealedNpm {
    dir: tempfile::TempDir,
    manifest: callisto_model::ArtifactManifestV1,
}

impl SealedNpm {
    fn new(package: &str, files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (name, content) in files {
            std::fs::write(dir.path().join(name), content).unwrap();
        }
        let sets = vec![callisto_model::DistributionSetV1 {
            package: ReleasePackageId::parse(package).unwrap(),
            version: "1.0.0".to_owned(),
            files: files
                .iter()
                .map(|(name, content)| callisto_model::DistributionFileV1 {
                    filename: (*name).to_owned(),
                    digest: ArtifactDigest::from_bytes(content.as_bytes()),
                    byte_length: content.len() as u64,
                })
                .collect(),
        }];
        let manifest = callisto_model::ArtifactManifestV1 {
            schema_version: 1,
            intent_digest: callisto_model::IntentDigest::parse(&"a".repeat(64)).unwrap(),
            source_commit: callisto_model::CommitSha::parse(&"b".repeat(40)).unwrap(),
            entries: Vec::new(),
            distributions: sets,
        };
        Self { dir, manifest }
    }

    fn verified(&self) -> VerifiedArtifactManifest<'_> {
        VerifiedArtifactManifest::for_tests(&self.manifest, self.dir.path().to_path_buf())
    }
}

/// A cargo publish names its registry unless it is crates.io; dropping the flag would send a private crate to crates.io.
#[test]
fn a_cargo_publish_names_a_custom_registry_and_omits_the_default() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"2.0.0\"\n",
    )
    .unwrap();
    for (key, expected) in [("my-registry", Some("my-registry")), (RegistryKey::CRATES_IO, None)] {
        let runner = RecordingRunner(std::sync::Mutex::new(Vec::new()));
        let context = ProviderContext::new(root.path(), &runner, None);
        let publish = operation(key, "demo", "2.0.0");
        adapter_for(Ecosystem::Cargo)
            .publish(&context, &operation_id(Ecosystem::Cargo, &publish), &publish, None)
            .unwrap();
        let args = runner.0.lock().unwrap()[0].1.clone();
        let named = args
            .iter()
            .position(|arg| arg == "--registry")
            .map(|at| args[at + 1].as_str());
        assert_eq!(named, expected, "{key}: {args:?}");
    }
}

/// Yarn packs, `npm` publishes, so a registry configured in callisto.toml reaches the publish whatever the workspace
/// uses.
#[test]
fn a_configured_npm_registry_reaches_the_publish_in_a_yarn_workspace() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("yarn.lock"), "").unwrap();
        let runner = PackingRunner::new("s-lib-1.0.0.tgz", "@s/lib", "1.0.0");
        let context = ProviderContext::new(root.path(), &runner, None);
        let mut publish = operation("npm", "@s/lib", "1.0.0");
        publish.registry.endpoint = Some("https://npm.corp.example/".to_owned());

        adapter_for(Ecosystem::Npm)
            .publish(&context, &operation_id(Ecosystem::Npm, &publish), &publish, None)
            .unwrap();
        let calls = runner.calls();
        assert_eq!(calls[0].0, "yarn");
        assert_eq!(calls[0].1[0], "pack");
        assert_eq!(calls[1].0, "npm");
        assert!(
            calls[1]
                .1
                .windows(2)
                .any(|pair| pair == ["--registry", "https://npm.corp.example/"]),
            "{calls:?}"
        );
    });
}

/// Observing and publishing must read one `.npmrc`, or the version looked for and the version published could be on
/// different registries. Both resolve the workspace that owns the package, by its declaration and not by a lockfile.
#[test]
fn observing_and_publishing_a_nested_npm_package_all_run_in_the_workspace_that_owns_it() {
    temp_env::with_var_unset("CALLISTO_PUBLISH_NPM_CONFIG", || {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("package.json", r#"{"name":"marker","private":true}"#);
        write(
            "web/package.json",
            r#"{"name":"web","private":true,"workspaces":["packages/*"]}"#,
        );
        write("web/.npmrc", "registry=https://nested.example.test/\n");
        write("web/packages/a/package.json", r#"{"name":"a","version":"1.0.0"}"#);
        let runner = PackingRunner::new("a-1.0.0.tgz", "a", "1.0.0");
        let context = ProviderContext::new(root.path(), &runner, None);
        let adapter = adapter_for(Ecosystem::Npm);

        let mut package = operation("npm", "a", "1.0.0");
        package.package_dir = PathBuf::from("web/packages/a");
        adapter.observe_once(&context, &package).unwrap();
        adapter
            .publish(&context, &operation_id(Ecosystem::Npm, &package), &package, None)
            .unwrap();

        let calls = runner.calls();
        let steps: Vec<&str> = calls.iter().map(|(_, args, _)| args[0].as_str()).collect();
        assert_eq!(steps, ["view", "pack", "publish"], "{calls:?}");
        assert_eq!(
            calls[0].2,
            root.path().join("web"),
            "observation reads the owning workspace"
        );
        assert_eq!(
            calls[1].2,
            root.path().join("web/packages/a"),
            "the package is packed where it is"
        );
        assert_eq!(
            calls[2].2,
            root.path().join("web"),
            "the publish reads the owning workspace's .npmrc"
        );
    });
}

/// A credential withheld from a build backend is either a secret the redactor knows or a name known to carry
/// no secret value, so a new secret cannot be added here and escape redaction in an error.
#[test]
fn every_credential_withheld_from_a_build_is_redacted_or_known_not_to_be_secret() {
    const NOT_SECRET: &[&str] = &[
        "UV_PUBLISH_USERNAME",
        "TWINE_USERNAME",
        "NPM_CONFIG_USERCONFIG",
        "CALLISTO_PUBLISH_NPM_CONFIG",
        "ACTIONS_ID_TOKEN_REQUEST_URL",
    ];
    for name in callisto_model::CredentialPolicy::build_withheld() {
        assert!(
            callisto_model::SECRET_CREDENTIAL_ENV.contains(name) || NOT_SECRET.contains(name),
            "`{name}` is neither redacted from output nor listed as carrying no secret"
        );
    }
}

#[test]
fn cargo_publisher_environment_selects_only_the_target_registry_case_insensitively() {
    const VARS: &[(&str, &str)] = &[
        ("CARGO_REGISTRY_TOKEN", "crates-io-secret"),
        ("CARGO_REGISTRIES_MY_REG_TOKEN", "my-reg-secret"),
        ("cargo_registries_lower_reg_token", "lower-secret"),
        ("CARGO_REGISTRIES_EMPTY_TOKEN", ""),
        ("NPM_TOKEN", "npm-secret"),
    ];
    assert_eq!(
        publisher_env(Ecosystem::Cargo, RegistryKey::CRATES_IO, VARS),
        owned(&[("CARGO_REGISTRY_TOKEN", "crates-io-secret")])
    );
    assert_eq!(
        publisher_env(Ecosystem::Cargo, "my-reg", VARS),
        owned(&[("CARGO_REGISTRIES_MY_REG_TOKEN", "my-reg-secret")])
    );
    assert_eq!(
        publisher_env(Ecosystem::Cargo, "lower-reg", VARS),
        owned(&[("CARGO_REGISTRIES_LOWER_REG_TOKEN", "lower-secret")])
    );
    assert!(publisher_env(Ecosystem::Cargo, "empty", VARS).is_empty());
    assert!(publisher_env(Ecosystem::Cargo, "other-reg", VARS).is_empty());
}

#[test]
fn cargo_publish_uses_publisher_runner_with_only_the_target_registry_token() {
    type RecordedCall = (String, Vec<(String, String)>);
    struct PublisherEnvRecorder(std::sync::Mutex<Vec<RecordedCall>>);
    impl callisto_model::CommandRunner for PublisherEnvRecorder {
        fn run(
            &self,
            _program: &str,
            _args: &[&str],
            _cwd: &Path,
        ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
            panic!("cargo publish must use run_with_timeout_publisher")
        }

        fn run_with_timeout_publisher(
            &self,
            program: &str,
            _args: &[&str],
            _cwd: &Path,
            _timeout: std::time::Duration,
            env: &[(&str, &str)],
        ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
            self.0.lock().unwrap().push((
                program.to_owned(),
                env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
            ));
            Ok(callisto_model::CommandOutput {
                exit_code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
            })
        }

        fn run_with_stdin(
            &self,
            program: &str,
            args: &[&str],
            cwd: &Path,
            _stdin: &[u8],
        ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
            self.run(program, args, cwd)
        }
    }

    temp_env::with_vars(
        [
            ("CARGO_REGISTRY_TOKEN", Some("crates-io-secret")),
            ("CARGO_REGISTRIES_MY_REG_TOKEN", Some("my-reg-secret")),
            ("CARGO_REGISTRIES_OTHER_TOKEN", Some("other-secret")),
        ],
        || {
            let root = tempfile::tempdir().unwrap();
            std::fs::write(
                root.path().join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"2.0.0\"\n",
            )
            .unwrap();

            let runner = PublisherEnvRecorder(std::sync::Mutex::new(Vec::new()));
            let context = ProviderContext::new(root.path(), &runner, None);
            let named = operation("my-reg", "demo", "2.0.0");
            adapter_for(Ecosystem::Cargo)
                .publish(&context, &operation_id(Ecosystem::Cargo, &named), &named, None)
                .unwrap();
            let default = operation(RegistryKey::CRATES_IO, "demo", "2.0.0");
            adapter_for(Ecosystem::Cargo)
                .publish(&context, &operation_id(Ecosystem::Cargo, &default), &default, None)
                .unwrap();

            let calls = runner.0.lock().unwrap();
            assert_eq!(
                calls[0],
                (
                    "cargo".to_owned(),
                    vec![("CARGO_REGISTRIES_MY_REG_TOKEN".to_owned(), "my-reg-secret".to_owned())]
                )
            );
            assert_eq!(
                calls[1],
                (
                    "cargo".to_owned(),
                    vec![("CARGO_REGISTRY_TOKEN".to_owned(), "crates-io-secret".to_owned())]
                )
            );
        },
    );
}

/// No child inherits the OIDC request, so trusted publishing works only if the publisher is handed it.
#[test]
fn npm_publisher_environment_hands_npm_the_oidc_request() {
    let env = publisher_env(
        Ecosystem::Npm,
        "npm",
        &[
            ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "oidc"),
            ("ACTIONS_ID_TOKEN_REQUEST_URL", "https://oidc.example"),
        ],
    );
    assert_eq!(
        env,
        owned(&[
            ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", "oidc"),
            ("ACTIONS_ID_TOKEN_REQUEST_URL", "https://oidc.example"),
        ])
    );
}

#[test]
fn npm_integrity_differs_only_on_a_sha512_that_is_not_the_tarballs() {
    // `sha512` of the bytes `abc`.
    let abc = "\"sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==\"";
    assert!(!npm::npm_integrity_differs(abc, b"abc"));
    assert!(npm::npm_integrity_differs(abc, b"abd"));
    for unknown in ["", "\"sha1-qZk+NkcGgWq6PiVxeFDCbJzQ2J0=\"", "{\"error\":{}}"] {
        assert!(!npm::npm_integrity_differs(unknown, b"abd"), "{unknown}");
    }
}

#[test]
fn the_crates_io_checksum_is_read_from_the_sharded_index_entry() {
    for (name, path) in [
        ("a", "1/a"),
        ("ab", "2/ab"),
        ("abc", "3/a/abc"),
        ("Serde_JSON", "se/rd/serde_json"),
    ] {
        assert_eq!(
            cargo::crates_io_index_url(name),
            format!("https://index.crates.io/{path}")
        );
    }
    let index = "{\"vers\":\"1.0.0\",\"cksum\":\"aa\"}\n{\"vers\":\"1.1.0\",\"cksum\":\"bb\"}\n";
    let version = |raw| Version::parse(raw, VersionGrammar::SemVer).expect("valid version");
    assert_eq!(cargo::index_checksum(index, &version("1.1.0")).as_deref(), Some("bb"));
    assert_eq!(cargo::index_checksum(index, &version("2.0.0")), None);
}
