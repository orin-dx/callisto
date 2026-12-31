use std::path::Path;

use callisto_model::{
    ApplyPermit, CommandError, CommandOutput, CommandRunner, ManifestDecl, ManifestFormat, PackageId, Severity,
    Version, VersionGrammar,
};

use super::*;
use crate::plan::{PlannedBump, VersionPlan};

#[test]
fn staging_a_written_path_named_with_a_glob_stages_only_that_path() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    for path in ["p/odd*/a", "p/odd-other/a"] {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), "1\n").unwrap();
    }
    callisto_fixtures::git::run_git(root, &["add", "-A"]);
    callisto_fixtures::git::run_git(root, &["commit", "-q", "-m", "init"]);
    std::fs::write(root.join("p/odd*/a"), "2\n").unwrap();
    std::fs::write(root.join("p/odd-other/a"), "2\n").unwrap();

    let written = PathBuf::from("p/odd*/a");
    let permit = ApplyPermit::granted_unless_dry_run(false).expect("real run permit");
    GitAccess::new(root, &callisto_fixtures::git::GitRunner)
        .stage_paths(&[&written], &permit)
        .unwrap();

    let staged = callisto_fixtures::git::GitRunner
        .run("git", &["diff", "--cached", "--name-only"], root)
        .unwrap();
    assert_eq!(staged.stdout, "p/odd*/a\n");
}

/// A no-op runner that always reports success for any git command.
struct NoopRunner;

impl CommandRunner for NoopRunner {
    fn run(&self, _program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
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

type CallLog = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<String>)>>>;

/// Records every (program, args) pair that CommandRunner::run is called with, and answers `--version` with `version`.
struct RecordingRunner {
    calls: CallLog,
    version: &'static str,
}

impl CommandRunner for RecordingRunner {
    fn run(&self, program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        self.calls
            .lock()
            .unwrap()
            .push((program.to_string(), args.iter().map(|s| s.to_string()).collect()));
        let stdout = if args == ["--version"] { self.version } else { "" };
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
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

fn cargo_version(v: &str) -> Version {
    Version::parse(v, VersionGrammar::SemVer).expect("valid semver")
}

/// A bump-precondition failure inside a batched group must block
/// every rewrite in that group and leave the manifest byte-for-byte
/// unchanged (no rewrite is ever attempted, persist is never called).
#[test]
fn batched_group_bump_precondition_failure_skips_all_rewrites_in_group() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    let original = "[package]\nname = \"my-crate\"\nversion = \"2.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"\nother = \"1.0.0\"\n";
    std::fs::write(&cargo_toml_path, original).unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        rewrites: vec![
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(manifest_rel.clone()),
                    name: "helper".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:helper").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(manifest_rel.clone()),
                    name: "other".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:other").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
        ],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);

    assert!(
        matches!(result, Err(GraphError::UnexpectedManifestVersion { .. })),
        "bump precondition failure must return UnexpectedManifestVersion; got: {result:?}"
    );

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert_eq!(
            on_disk, original,
            "manifest must be byte-for-byte unchanged: no rewrite in the group may be applied and persist must never be called when the bump precondition fails"
        );
}

/// A batched group where the bump is skipped
/// (already at target) but a rewrite succeeds must still write the
/// rewrite's mutation to disk (not silently dropped).
#[test]
fn batched_group_skipped_bump_still_writes_a_successful_rewrite_to_disk() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    let original = "[package]\nname = \"my-crate\"\nversion = \"1.1.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"\n";
    std::fs::write(&cargo_toml_path, original).unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        rewrites: vec![crate::cascade::SpecRewrite {
            key: crate::cascade::RewriteKey {
                locator: Default::default(),
                target: DepWriteTarget::Manifest(manifest_rel.clone()),
                name: "helper".to_string(),
                kind: Some(callisto_model::DepKind::Runtime),
            },
            dependency: PackageId::parse("cargo:helper").unwrap(),
            from: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                "^1.0.0".to_string(),
            ),
            to: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.2.0", callisto_model::Ecosystem::Cargo).unwrap(),
                "^1.2.0".to_string(),
            ),
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    assert!(result.is_ok(), "apply_version_plan should succeed: {result:?}");

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(
        on_disk.contains("version = \"1.1.0\""),
        "version must remain at the already-correct target"
    );
    assert!(
        on_disk.contains("helper = \"^1.2.0\""),
        "the rewrite's mutation must not be silently dropped"
    );
}

/// When only a Cargo package is bumped, the Python lockfile (`uv.lock`)
/// must NOT appear in `staged`, even when it exists on disk alongside
/// `Cargo.lock`.
#[test]
fn cargo_only_bump_does_not_stage_python_lockfile() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    // Place both a Cargo lockfile and a Python lockfile on disk.
    std::fs::write(root.join("Cargo.lock"), "# fake Cargo.lock").unwrap();
    std::fs::write(root.join("uv.lock"), "# fake uv.lock").unwrap();

    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid package id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![], // no manifest writes — keeps test self-contained
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let outcome =
        apply_version_plan(root, &plan, &NoopRunner, &opts, &permit).expect("apply_version_plan should succeed");

    let staged_names: Vec<&str> = outcome.staged.iter().filter_map(|p| p.to_str()).collect();

    assert!(
        staged_names.contains(&"Cargo.lock"),
        "Cargo.lock should be staged when a Cargo package is bumped, got: {staged_names:?}"
    );
    assert!(
        !staged_names.contains(&"uv.lock"),
        "uv.lock must NOT be staged when no Python package is bumped, got: {staged_names:?}"
    );
}

/// A `CommandRunner` that fails every call, echoing a stderr containing
/// an authenticated GitHub remote URL -- the realistic shape a `git add`/
/// `git rm --cached` failure could surface in CI.
struct LeakyGitRunner;

impl CommandRunner for LeakyGitRunner {
    fn run(&self, _program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        Ok(CommandOutput {
                exit_code: Some(128),
                stdout: String::new(),
                stderr: "fatal: unable to access 'https://x-access-token:ghs_leaked_secret@github.com/org/repo.git/': The requested URL returned error: 403".to_string(),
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

/// A `git add` failure while staging a bumped lockfile must not leak an
/// authenticated remote URL's credential into the resulting `GraphError`.
#[test]
fn git_add_staging_failure_redacts_credential_from_error() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(root.join("Cargo.lock"), "# fake Cargo.lock").unwrap();

    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid package id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let err = apply_version_plan(root, &plan, &LeakyGitRunner, &opts, &permit)
        .expect_err("git add failure must surface as an Err");

    let rendered = format!("{err}");
    assert!(
        !rendered.contains("ghs_leaked_secret"),
        "credential must not survive redaction, got: {rendered}"
    );
    assert!(rendered.contains("[REDACTED]"), "got: {rendered}");
}

/// When `refresh_lockfiles: true` and the plan bumps a Cargo package,
/// `cargo update --workspace` must be called so that `Cargo.lock` is
/// regenerated after the version bump. This prevents `cargo publish --locked`
/// from failing with "lock file needs to be updated but --locked was passed".
///
/// The result must appear in `ApplyOutcome::lockfile_refresh_results`.
#[test]
fn refresh_lockfiles_calls_cargo_update_workspace_when_cargo_bumped() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(root.join("Cargo.lock"), "# stale lock").unwrap();

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = RecordingRunner {
        calls: std::sync::Arc::clone(&calls),
        version: "",
    };

    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid package id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    let outcome = apply_version_plan(root, &plan, &runner, &opts, &permit).expect("apply_version_plan should succeed");

    let recorded = calls.lock().unwrap().clone();
    let cargo_update_called = recorded
        .iter()
        .any(|(prog, args)| prog == "cargo" && args.iter().any(|a| a == "update"));
    assert!(
        cargo_update_called,
        "cargo update must be called when refresh_lockfiles=true and Cargo package is bumped; calls: {recorded:?}"
    );

    let refresh_results = outcome
        .lockfile_refresh_results
        .expect("lockfile_refresh_results must be Some when refresh ran");
    assert!(
        refresh_results.iter().any(|r| r.filename.as_os_str() == "Cargo.lock"),
        "Cargo.lock must appear in lockfile_refresh_results; got: {refresh_results:?}"
    );
}

#[test]
fn refresh_lockfiles_includes_every_bump_and_dependency_write_ecosystem() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='dual'\nversion='1.0.0'\nedition='2021'\n",
    )
    .unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"dual","version":"1.0.0","dependencies":{"dual-dep":"1.0.0"}}"#,
    )
    .unwrap();
    for lockfile in [
        "Cargo.lock",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
    ] {
        std::fs::write(root.join(lockfile), "lock").unwrap();
    }
    let package_json = PathBuf::from("package.json");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:dual").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![
                VersionWriteTarget::Manifest(PathBuf::from("Cargo.toml")),
                VersionWriteTarget::Manifest(package_json.clone()),
            ],
        }],
        rewrites: vec![crate::cascade::SpecRewrite {
            key: crate::cascade::RewriteKey {
                locator: Default::default(),
                target: DepWriteTarget::Manifest(package_json),
                name: "dual-dep".to_string(),
                kind: Some(callisto_model::DepKind::Runtime),
            },
            dependency: PackageId::parse("npm:dual-dep").unwrap(),
            from: callisto_model::DepSpec::Exact(cargo_version("1.0.0")),
            to: callisto_model::DepSpec::Exact(cargo_version("1.1.0")),
        }],
        ..Default::default()
    };
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = RecordingRunner {
        calls: std::sync::Arc::clone(&calls),
        version: "",
    };
    let outcome = apply_version_plan(
        root,
        &plan,
        &runner,
        &ApplyOptions {
            refresh_lockfiles: true,
            transient: false,
        },
        &ApplyPermit::force_for_tests(),
    )
    .expect("both manifest ecosystems must refresh");
    let refreshed = outcome.lockfile_refresh_results.unwrap();
    for lockfile in [
        "Cargo.lock",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
    ] {
        assert!(
            refreshed.iter().any(|item| item.filename.as_os_str() == lockfile),
            "missing refresh for {lockfile}: {refreshed:?}"
        );
    }
    let recorded = calls.lock().unwrap();
    assert!(recorded
        .iter()
        .any(|(program, args)| program == "cargo" && args.first().is_some_and(|arg| arg == "update")));
    assert!(recorded
        .iter()
        .any(|(program, args)| program == "pnpm" && args.first().is_some_and(|arg| arg == "install")));
    assert!(!refreshed.iter().any(|item| item.filename.as_os_str() == "uv.lock"));
}

#[test]
fn dependency_rewrite_only_plan_refreshes_its_manifest_ecosystem() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"consumer","version":"1.0.0","dependencies":{"dep":"1.0.0"}}"#,
    )
    .unwrap();
    std::fs::write(root.join("pnpm-lock.yaml"), "lock").unwrap();
    let plan = VersionPlan {
        rewrites: vec![crate::cascade::SpecRewrite {
            key: crate::cascade::RewriteKey {
                locator: Default::default(),
                target: DepWriteTarget::Manifest(PathBuf::from("package.json")),
                name: "dep".to_string(),
                kind: Some(callisto_model::DepKind::Runtime),
            },
            dependency: PackageId::parse("npm:dep").unwrap(),
            from: callisto_model::DepSpec::Exact(cargo_version("1.0.0")),
            to: callisto_model::DepSpec::Exact(cargo_version("1.1.0")),
        }],
        ..Default::default()
    };
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = RecordingRunner {
        calls: std::sync::Arc::clone(&calls),
        version: "",
    };
    let outcome = apply_version_plan(
        root,
        &plan,
        &runner,
        &ApplyOptions {
            refresh_lockfiles: true,
            transient: false,
        },
        &ApplyPermit::force_for_tests(),
    )
    .expect("dependency target must activate its ecosystem");
    assert!(outcome
        .lockfile_refresh_results
        .unwrap()
        .iter()
        .any(|item| item.filename.as_os_str() == "pnpm-lock.yaml"));
    assert!(calls
        .lock()
        .unwrap()
        .iter()
        .any(|(program, args)| program == "pnpm" && args.first().is_some_and(|arg| arg == "install")));
}

/// When `refresh_lockfiles: false` (the default), `cargo update` must NOT
/// be called — callers that do not request a refresh should see no extra
/// subprocess invocations.
#[test]
fn refresh_lockfiles_false_does_not_call_cargo_update() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(root.join("Cargo.lock"), "# lock").unwrap();

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = RecordingRunner {
        calls: std::sync::Arc::clone(&calls),
        version: "",
    };

    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid package id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default(); // refresh_lockfiles: false
    let outcome = apply_version_plan(root, &plan, &runner, &opts, &permit).expect("apply_version_plan should succeed");

    let recorded = calls.lock().unwrap().clone();
    let cargo_update_called = recorded
        .iter()
        .any(|(prog, args)| prog == "cargo" && args.iter().any(|a| a == "update"));
    assert!(
        !cargo_update_called,
        "cargo update must NOT be called when refresh_lockfiles=false; calls: {recorded:?}"
    );
    assert!(
        outcome.lockfile_refresh_results.is_none(),
        "lockfile_refresh_results must be None when refresh_lockfiles=false"
    );
}

fn npm_bump() -> PlannedBump {
    PlannedBump {
        package: PackageId::parse("npm:my-pkg").expect("valid package id"),
        from: cargo_version("1.0.0"),
        to: cargo_version("1.1.0"),
        severity: Severity::Minor,
        governed_by: None,
        trigger: None,
        writes: vec![],
    }
}

fn pypi_bump() -> PlannedBump {
    PlannedBump {
        package: PackageId::parse("pypi:my-pkg").expect("valid package id"),
        from: cargo_version("1.0.0"),
        to: cargo_version("1.1.0"),
        severity: Severity::Minor,
        governed_by: None,
        trigger: None,
        writes: vec![],
    }
}

/// Each npm-family lockfile gets its own refresh command when it exists
/// on disk and an npm package was bumped.
#[test]
fn refresh_lockfiles_calls_the_right_npm_family_command_per_lockfile() {
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "package-lock.json",
            "npm",
            &["install", "--package-lock-only", "--ignore-scripts"],
        ),
        (
            "pnpm-lock.yaml",
            "pnpm",
            &["install", "--lockfile-only", "--ignore-scripts"],
        ),
        ("yarn.lock", "yarn", &["install", "--mode", "update-lockfile"]),
        ("bun.lock", "bun", &["install", "--lockfile-only", "--ignore-scripts"]),
        ("bun.lockb", "bun", &["install", "--lockfile-only", "--ignore-scripts"]),
    ];

    for (lockfile, program, args) in cases {
        let dir = tempfile::tempdir().expect("create tempdir");
        let root = dir.path();
        std::fs::write(root.join(lockfile), "# lock").unwrap();

        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = RecordingRunner {
            calls: std::sync::Arc::clone(&calls),
            version: "",
        };

        let plan = VersionPlan {
            bumps: vec![npm_bump()],
            ..Default::default()
        };

        let permit = ApplyPermit::force_for_tests();
        let opts = ApplyOptions {
            refresh_lockfiles: true,
            transient: false,
        };
        let outcome =
            apply_version_plan(root, &plan, &runner, &opts, &permit).expect("apply_version_plan should succeed");

        let recorded = calls.lock().unwrap().clone();
        let expected_args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        assert!(
            recorded.iter().any(|(p, a)| p == program && a == &expected_args),
            "expected `{program} {}` to run for {lockfile}; calls: {recorded:?}",
            expected_args.join(" ")
        );

        let results = outcome
            .lockfile_refresh_results
            .expect("lockfile_refresh_results must be Some");
        assert!(
            results.iter().any(|r| r.filename.as_os_str() == *lockfile),
            "{lockfile} must appear in lockfile_refresh_results; got: {results:?}"
        );
    }
}

/// pdm is the third alternative in the pypi lockfile chain, tried only
/// when neither uv.lock nor poetry.lock exist.
#[test]
fn refresh_lockfiles_calls_pdm_lock_update_reuse_when_only_pdm_lock_exists() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(root.join("pdm.lock"), "# lock").unwrap();

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = RecordingRunner {
        calls: std::sync::Arc::clone(&calls),
        version: "",
    };

    let plan = VersionPlan {
        bumps: vec![pypi_bump()],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    let outcome = apply_version_plan(root, &plan, &runner, &opts, &permit).expect("apply_version_plan should succeed");

    let recorded = calls.lock().unwrap().clone();
    assert!(
        recorded
            .iter()
            .any(|(p, a)| p == "pdm" && a == &["lock".to_string(), "--update-reuse".to_string()]),
        "expected `pdm lock --update-reuse`; calls: {recorded:?}"
    );
    let results = outcome.lockfile_refresh_results.expect("must be Some");
    assert!(results.iter().any(|r| r.filename.as_os_str() == "pdm.lock"));
}

/// Runs `apply_version_plan` over a bumped Python package in a directory holding only `lockfiles`
/// and returns the programs and arguments the refresh invoked.
fn python_refresh_calls(lockfiles: &[&str]) -> Vec<(String, Vec<String>)> {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    for lockfile in lockfiles {
        std::fs::write(root.join(lockfile), "# lock").unwrap();
    }
    let runner = RecordingRunner {
        calls: CallLog::default(),
        version: "Poetry (version 2.2.1)",
    };
    let plan = VersionPlan {
        bumps: vec![pypi_bump()],
        ..Default::default()
    };
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    apply_version_plan(root, &plan, &runner, &opts, &ApplyPermit::force_for_tests()).expect("apply should succeed");

    runner.calls.lock().unwrap().clone()
}

fn refreshed_python_tools(calls: &[(String, Vec<String>)]) -> Vec<&str> {
    calls
        .iter()
        .filter(|(program, args)| ["uv", "poetry", "pdm"].contains(&program.as_str()) && args[0] == "lock")
        .map(|(program, _)| program.as_str())
        .collect()
}

/// Poetry 1's `poetry lock` updates locked dependencies, so a refresh through it stops the run before any write.
#[test]
fn poetry_1_is_refused_before_any_write() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(root.join("poetry.lock"), "# lock").unwrap();
    let pyproject = "[project]\nname = \"my-pkg\"\nversion = \"1.0.0\"\n";
    std::fs::write(root.join("pyproject.toml"), pyproject).unwrap();
    let runner = RecordingRunner {
        calls: CallLog::default(),
        version: "Poetry (version 1.8.5)",
    };
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            writes: vec![VersionWriteTarget::Manifest(PathBuf::from("pyproject.toml"))],
            ..pypi_bump()
        }],
        ..Default::default()
    };
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };

    let err = apply_version_plan(root, &plan, &runner, &opts, &ApplyPermit::force_for_tests())
        .expect_err("Poetry 1 must be refused");

    assert!(
        matches!(&err, GraphError::Command(CommandError::IncompatibleVersion { program, .. }) if program == "poetry"),
        "got: {err:?}"
    );
    assert_eq!(std::fs::read_to_string(root.join("pyproject.toml")).unwrap(), pyproject);
    assert!(refreshed_python_tools(&runner.calls.lock().unwrap()).is_empty());
}

/// A repository carrying several Python lockfiles refreshes exactly one: uv, then poetry, then pdm.
#[test]
fn refresh_lockfiles_refreshes_a_single_python_lockfile_in_uv_poetry_pdm_order() {
    assert_eq!(
        refreshed_python_tools(&python_refresh_calls(&["uv.lock", "poetry.lock", "pdm.lock"])),
        ["uv"]
    );
    assert_eq!(
        refreshed_python_tools(&python_refresh_calls(&["poetry.lock", "pdm.lock"])),
        ["poetry"]
    );
}

/// A `CommandRunner` whose configured program always fails with a fixed
/// exit code and stderr; every other program succeeds.
struct FailingProgramRunner {
    failing_program: &'static str,
    exit_code: i32,
    stderr: &'static str,
}

struct FailingGitRmRunner {
    calls: std::sync::Arc<std::sync::Mutex<Vec<Vec<String>>>>,
}

impl CommandRunner for FailingGitRmRunner {
    fn run(&self, program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        self.calls
            .lock()
            .unwrap()
            .push(args.iter().map(|arg| (*arg).to_string()).collect());
        let fails = program == "git" && args.first() == Some(&"rm");
        Ok(CommandOutput {
            exit_code: Some(if fails { 1 } else { 0 }),
            stdout: String::new(),
            stderr: if fails {
                "index removal failed".to_string()
            } else {
                String::new()
            },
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

impl CommandRunner for FailingProgramRunner {
    fn run(&self, program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        if program == self.failing_program {
            return Ok(CommandOutput {
                exit_code: Some(self.exit_code),
                stdout: String::new(),
                stderr: self.stderr.to_string(),
            });
        }
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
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

/// A lockfile refresh command that exits non-zero must stop `version`
/// with a coded error naming the command and the lockfile, instead of
/// being swallowed into a result entry.
#[test]
fn refresh_lockfiles_failure_stops_apply_with_coded_error_naming_command_and_lockfile() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(root.join("pnpm-lock.yaml"), "# lock").unwrap();
    std::fs::write(root.join("package.json"), r#"{"name":"my-pkg","version":"1.0.0"}"#).unwrap();
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    let changeset = PathBuf::from(".changeset/pending.md");
    std::fs::write(root.join(&changeset), "---\nnpm: patch\n---\n\nFix\n").unwrap();

    let runner = FailingProgramRunner {
        failing_program: "pnpm",
        exit_code: 1,
        stderr: "ERR_PNPM_NO_LOCKFILE",
    };

    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            writes: vec![VersionWriteTarget::Manifest(PathBuf::from("package.json"))],
            ..npm_bump()
        }],
        consumed_changesets: vec![changeset.clone()],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    let result = apply_version_plan(root, &plan, &runner, &opts, &permit);

    let err = result.expect_err("a failed lockfile refresh must stop apply_version_plan");
    assert!(
        matches!(err, GraphError::LockfileRefreshFailed { .. }),
        "expected LockfileRefreshFailed; got: {err:?}"
    );
    let rendered = format!("{err}");
    assert!(
        rendered.contains("pnpm-lock.yaml"),
        "error must name the lockfile: {rendered}"
    );
    assert!(
        rendered.contains("pnpm install --lockfile-only --ignore-scripts"),
        "error must name the command: {rendered}"
    );
    assert!(
        root.join(changeset).exists(),
        "refresh failure must retain the changeset input"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["version"], "1.1.0",
        "the failure must occur after the manifest write"
    );
}

#[test]
fn staging_failure_retains_consumed_changeset_input() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(root.join("pnpm-lock.yaml"), "# lock").unwrap();
    std::fs::write(root.join("package.json"), r#"{"name":"my-pkg","version":"1.0.0"}"#).unwrap();
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    let changeset = PathBuf::from(".changeset/pending.md");
    std::fs::write(root.join(&changeset), "---\nnpm: patch\n---\n\nFix\n").unwrap();
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            writes: vec![VersionWriteTarget::Manifest(PathBuf::from("package.json"))],
            ..npm_bump()
        }],
        consumed_changesets: vec![changeset.clone()],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        ..Default::default()
    };
    let runner = FailingProgramRunner {
        failing_program: "git",
        exit_code: 1,
        stderr: "index write failed",
    };
    let result = apply_version_plan(
        root,
        &plan,
        &runner,
        &ApplyOptions {
            refresh_lockfiles: false,
            transient: false,
        },
        &ApplyPermit::force_for_tests(),
    );
    assert!(matches!(result, Err(GraphError::Command(_))), "got {result:?}");
    assert!(
        root.join(changeset).exists(),
        "staging failure must retain the changeset input"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("package.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["version"], "1.1.0",
        "the staging error follows the manifest write"
    );
}

#[test]
fn changeset_removal_is_attempted_only_after_generated_state_is_staged() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"pkg\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    let changeset = PathBuf::from(".changeset/pending.md");
    std::fs::write(root.join(&changeset), "---\npkg: patch\n---\n\nFix\n").unwrap();
    let manifest = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:pkg").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.0.1"),
            severity: Severity::Patch,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest.clone())],
        }],
        consumed_changesets: vec![changeset.clone()],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        ..Default::default()
    };
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = FailingGitRmRunner { calls: calls.clone() };
    let result = apply_version_plan(
        root,
        &plan,
        &runner,
        &ApplyOptions {
            refresh_lockfiles: false,
            transient: false,
        },
        &ApplyPermit::force_for_tests(),
    );
    assert!(matches!(result, Err(GraphError::Command(_))), "got {result:?}");
    assert!(
        root.join(changeset).exists(),
        "the changeset remains available when staging its deletion fails"
    );
    let calls = calls.lock().unwrap();
    let add = calls
        .iter()
        .position(|args| args.first().is_some_and(|arg| arg == "add"))
        .unwrap();
    let rm = calls
        .iter()
        .position(|args| args.first().is_some_and(|arg| arg == "rm"))
        .unwrap();
    assert!(
        add < rm,
        "generated paths must be staged before consumed inputs: {calls:?}"
    );
}

#[test]
fn failed_pre_state_deletion_staging_keeps_the_only_retry_input() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let pre_json = PathBuf::from(".changeset/pre.json");
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join(&pre_json), r#"{"mode":"exit"}"#).unwrap();

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = FailingGitRmRunner { calls: calls.clone() };
    let result = apply_version_plan(
        root,
        &VersionPlan {
            delete_pre_json: Some(pre_json.clone()),
            ..Default::default()
        },
        &runner,
        &ApplyOptions {
            refresh_lockfiles: false,
            transient: false,
        },
        &ApplyPermit::force_for_tests(),
    );

    assert!(matches!(result, Err(GraphError::Command(_))), "got {result:?}");
    assert!(root.join(pre_json).exists(), "pre.json must remain available for retry");
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[vec![
            "rm",
            "--cached",
            "--ignore-unmatch",
            "--",
            ":(literal).changeset/pre.json"
        ]]
    );
}

#[test]
fn failed_no_bump_changeset_deletion_staging_keeps_untracked_input() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let changeset = PathBuf::from(".changeset/no-op.md");
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join(&changeset), "---\npkg: none\n---\n\nNo release\n").unwrap();

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = FailingGitRmRunner { calls: calls.clone() };
    let result = apply_version_plan(
        root,
        &VersionPlan {
            consumed_changesets: vec![changeset.clone()],
            archived_changesets: Vec::new(),
            inferred: Default::default(),
            ..Default::default()
        },
        &runner,
        &ApplyOptions {
            refresh_lockfiles: false,
            transient: false,
        },
        &ApplyPermit::force_for_tests(),
    );

    assert!(matches!(result, Err(GraphError::Command(_))), "got {result:?}");
    assert!(
        root.join(changeset).exists(),
        "untracked no-op input must remain retryable"
    );
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        &[vec![
            "rm",
            "--cached",
            "--ignore-unmatch",
            "--",
            ":(literal).changeset/no-op.md"
        ]]
    );
}

/// When a manifest is already at the plan's target version (from a prior
/// partially-applied run that crashed), `apply_version_plan` must NOT bump
/// it again (which would produce an unplanned 1.1.0 → 1.2.0 bump) and must
/// return `Ok` so the caller can complete the remaining operations safely.
///
/// The manifest write is skipped, but the path is still pushed to staged so
/// that `git add` re-stages any changes that were made in the prior run.
#[test]
fn apply_is_idempotent_when_manifest_already_at_target_version() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    // Manifest already at 1.1.0 — simulates a prior crashed apply.
    let cargo_toml_path = root.join("Cargo.toml");
    std::fs::write(
        &cargo_toml_path,
        "[package]\nname = \"my-crate\"\nversion = \"1.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();

    // Changeset file that would be consumed.
    let changeset_dir = root.join(".changeset");
    std::fs::create_dir_all(&changeset_dir).unwrap();
    std::fs::write(changeset_dir.join("my-change.md"), "---\nmy-crate: minor\n---\n").unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let cs_rel = PathBuf::from(".changeset/my-change.md");

    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        consumed_changesets: vec![cs_rel.clone()],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let outcome = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit)
        .expect("apply_version_plan must succeed when manifest is already at target version");

    // Manifest must stay at 1.1.0, not be bumped to 1.2.0.
    let content = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(
        content.contains("version = \"1.1.0\""),
        "manifest must remain at 1.1.0 after idempotent apply; content: {content}"
    );

    // Changeset file must be deleted.
    assert!(
        !root.join(&cs_rel).exists(),
        "changeset file must be deleted even on an idempotent apply"
    );

    // Manifest must still be staged (re-add for git).
    assert!(
        outcome.staged.contains(&manifest_rel),
        "Cargo.toml must be in staged even when the write was skipped; staged: {:?}",
        outcome.staged
    );

    // Changeset path must be staged for git rm.
    assert!(
        outcome.staged.contains(&cs_rel),
        "changeset path must be in staged so git rm --cached runs; staged: {:?}",
        outcome.staged
    );
}

/// When a manifest is at a version that is neither `from` nor `to`,
/// `apply_version_plan` must return an error — the workspace is in an
/// unexpected state that requires human intervention.
#[test]
fn apply_returns_error_when_manifest_has_unexpected_version() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    // Manifest at 2.0.0 — neither from=1.0.0 nor to=1.1.0.
    let cargo_toml_path = root.join("Cargo.toml");
    std::fs::write(
        &cargo_toml_path,
        "[package]\nname = \"my-crate\"\nversion = \"2.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);

    assert!(
        matches!(result, Err(GraphError::UnexpectedManifestVersion { .. })),
        "apply must fail with UnexpectedManifestVersion when manifest is at an unexpected \
             version; got: {result:?}"
    );

    // Manifest must be unchanged.
    let content = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(
        content.contains("version = \"2.0.0\""),
        "manifest must not be modified when apply fails; content: {content}"
    );
}

/// When a changeset file was already deleted by a prior partial run,
/// `apply_version_plan` must still push its path to `staged` so that
/// `git rm --cached --ignore-unmatch` is called for it. Without this,
/// a crashed-then-retried apply leaves the changeset in the git index.
#[test]
fn apply_stages_changeset_path_even_when_file_already_deleted() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    // Manifest already at 1.1.0 (prior run bumped it).
    let cargo_toml_path = root.join("Cargo.toml");
    std::fs::write(
        &cargo_toml_path,
        "[package]\nname = \"my-crate\"\nversion = \"1.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();

    // Changeset file does NOT exist — deleted by the prior partial run.
    let cs_rel = PathBuf::from(".changeset/deleted-change.md");
    assert!(
        !root.join(&cs_rel).exists(),
        "changeset file must not exist at test start"
    );

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        consumed_changesets: vec![cs_rel.clone()],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let outcome =
        apply_version_plan(root, &plan, &NoopRunner, &opts, &permit).expect("apply_version_plan must succeed");

    // Changeset path must be in staged regardless of whether the file existed.
    assert!(
        outcome.staged.contains(&cs_rel),
        "changeset path must be in staged even when file is already deleted; staged: {:?}",
        outcome.staged
    );
}

#[test]
fn apply_persists_bumps_loop_write_version_to_disk() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    std::fs::write(
        &cargo_toml_path,
        "[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    assert!(result.is_ok(), "apply_version_plan should succeed: {result:?}");

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(
        on_disk.contains("version = \"1.1.0\""),
        "bumps loop must persist write_version's mutation to disk; got:\n{on_disk}"
    );
}

#[test]
fn apply_persists_rewrites_loop_update_dependency_spec_to_disk() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    std::fs::write(
            &cargo_toml_path,
            "[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"\n",
        )
        .unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let key = crate::cascade::RewriteKey {
        locator: Default::default(),
        target: DepWriteTarget::Manifest(manifest_rel.clone()),
        name: "helper".to_string(),
        kind: Some(callisto_model::DepKind::Runtime),
    };
    let plan = VersionPlan {
        rewrites: vec![crate::cascade::SpecRewrite {
            key: key.clone(),
            dependency: PackageId::parse("cargo:helper").expect("valid id"),
            from: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                "^1.0.0".to_string(),
            ),
            to: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                "^1.1.0".to_string(),
            ),
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    assert!(result.is_ok(), "apply_version_plan should succeed: {result:?}");

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(
        on_disk.contains("helper = \"^1.1.0\""),
        "rewrites loop must persist update_dependency_spec's mutation to disk; got:\n{on_disk}"
    );
}

#[test]
fn rewrites_loop_update_dependency_spec_error_leaves_manifest_untouched_and_skips_persist() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    let original = "[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n";
    std::fs::write(&cargo_toml_path, original).unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let key = crate::cascade::RewriteKey {
        locator: Default::default(),
        target: DepWriteTarget::Manifest(manifest_rel.clone()),
        name: "nonexistent-dep".to_string(),
        kind: Some(callisto_model::DepKind::Runtime),
    };
    let plan = VersionPlan {
        rewrites: vec![crate::cascade::SpecRewrite {
            key: key.clone(),
            dependency: PackageId::parse("cargo:nonexistent-dep").expect("valid id"),
            from: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                "^1.0.0".to_string(),
            ),
            to: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                "^1.1.0".to_string(),
            ),
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);

    assert!(
        matches!(
            result,
            Err(GraphError::Manifest(
                callisto_model::ManifestError::DependencyNotFound { .. }
            ))
        ),
        "missing dependency must propagate as DependencyNotFound; got: {result:?}"
    );

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert_eq!(
        on_disk, original,
        "manifest must be byte-for-byte unchanged when update_dependency_spec errors before persist"
    );
}

/// Running `apply_version_plan` end-to-end over a Cargo
/// bump must produce on-disk bytes byte-identical to a direct
/// `open()` -> `write_version()` -> `persist()` sequence over the same
/// starting fixture — not merely a substring match.
#[test]
fn apply_version_plan_cargo_bump_produces_byte_identical_output_to_direct_mutate_then_persist() {
    let fixture = "[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n";
    let manifest_rel = PathBuf::from("Cargo.toml");
    let permit = ApplyPermit::force_for_tests();

    let dir_a = tempfile::tempdir().expect("create tempdir");
    std::fs::write(dir_a.path().join("Cargo.toml"), fixture).unwrap();
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        ..Default::default()
    };
    let opts = ApplyOptions::default();
    let result = apply_version_plan(dir_a.path(), &plan, &NoopRunner, &opts, &permit);
    assert!(result.is_ok(), "apply_version_plan should succeed: {result:?}");
    let via_apply = std::fs::read_to_string(dir_a.path().join("Cargo.toml")).unwrap();

    let dir_b = tempfile::tempdir().expect("create tempdir");
    std::fs::write(dir_b.path().join("Cargo.toml"), fixture).unwrap();
    let decl = ManifestDecl::new(manifest_rel.clone(), ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let ctx = OpenContext::bare(dir_b.path());
    let mut handle = open(&decl, &ctx).unwrap();
    handle.write_version(&cargo_version("1.1.0")).unwrap();
    handle.persist(&permit).unwrap();
    let via_direct = std::fs::read_to_string(dir_b.path().join("Cargo.toml")).unwrap();

    assert_eq!(
        via_apply, via_direct,
        "apply_version_plan's on-disk bytes must be byte-identical to a direct open->write_version->persist sequence"
    );
}

/// npm sibling: same byte-identity proof for a
/// `package.json` bump.
#[test]
fn apply_version_plan_npm_bump_produces_byte_identical_output_to_direct_mutate_then_persist() {
    let fixture = "{\n  \"name\": \"@myorg/pkg\",\n  \"version\": \"1.0.0\"\n}\n";
    let manifest_rel = PathBuf::from("package.json");
    let permit = ApplyPermit::force_for_tests();

    let dir_a = tempfile::tempdir().expect("create tempdir");
    std::fs::write(dir_a.path().join("package.json"), fixture).unwrap();
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("npm:@myorg/pkg").expect("valid id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        ..Default::default()
    };
    let opts = ApplyOptions::default();
    let result = apply_version_plan(dir_a.path(), &plan, &NoopRunner, &opts, &permit);
    assert!(result.is_ok(), "apply_version_plan should succeed: {result:?}");
    let via_apply = std::fs::read_to_string(dir_a.path().join("package.json")).unwrap();

    let dir_b = tempfile::tempdir().expect("create tempdir");
    std::fs::write(dir_b.path().join("package.json"), fixture).unwrap();
    let decl = ManifestDecl::new(
        manifest_rel.clone(),
        ManifestRole::Canonical,
        ManifestFormat::PackageJson,
    )
    .unwrap();
    let ctx = OpenContext::bare(dir_b.path());
    let mut handle = open(&decl, &ctx).unwrap();
    handle.write_version(&cargo_version("1.1.0")).unwrap();
    handle.persist(&permit).unwrap();
    let via_direct = std::fs::read_to_string(dir_b.path().join("package.json")).unwrap();

    assert_eq!(
        via_apply, via_direct,
        "apply_version_plan's on-disk bytes must be byte-identical to a direct open->write_version->persist sequence"
    );
}

#[test]
fn bumps_loop_write_version_error_leaves_manifest_untouched_and_skips_persist() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    let original = "package = { name = \"my-crate\", version = \"1.0.0\", edition = \"2021\" }\n";
    std::fs::write(&cargo_toml_path, original).unwrap();

    // Precondition: open and `current_version()` succeed, so a later failure is `write_version`'s own `as_table_mut()` step.
    let decl = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let ctx = OpenContext::bare(root);
    let precondition_handle = open(&decl, &ctx).unwrap();
    assert_eq!(
        precondition_handle.current_version().unwrap().render(),
        "1.0.0",
        "fixture must open successfully and current_version() must succeed via the inline table"
    );

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").expect("valid id"),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);

    assert!(
            matches!(
                result,
                Err(GraphError::Manifest(callisto_model::ManifestError::MissingField { field, .. })) if field == "package"
            ),
            "write_version must fail at the [package] as_table_mut() step, not earlier in open()/current_version(); got: {result:?}"
        );

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert_eq!(
        on_disk, original,
        "manifest must be byte-for-byte unchanged when write_version errors before persist"
    );
}

#[test]
#[cfg(unix)]
fn an_unwritable_later_bump_target_stops_the_run_before_any_manifest_is_written() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let crate_a_path = root.join("Cargo.toml");
    let crate_a_original = "[package]\nname = \"crate-a\"\nversion = \"1.0.0\"\nedition = \"2021\"\n";
    std::fs::write(&crate_a_path, crate_a_original).unwrap();

    let pkg_b_dir = root.join("pkg-b");
    std::fs::create_dir_all(&pkg_b_dir).unwrap();
    let crate_b_path = pkg_b_dir.join("Cargo.toml");
    let crate_b_original = "[package]\nname = \"crate-b\"\nversion = \"1.0.0\"\nedition = \"2021\"\n";
    std::fs::write(&crate_b_path, crate_b_original).unwrap();

    let crate_a_rel = PathBuf::from("Cargo.toml");
    let crate_b_rel = PathBuf::from("pkg-b/Cargo.toml");

    let plan = VersionPlan {
        bumps: vec![
            PlannedBump {
                package: PackageId::parse("cargo:crate-a").expect("valid id"),
                from: cargo_version("1.0.0"),
                to: cargo_version("1.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(crate_a_rel.clone())],
            },
            PlannedBump {
                package: PackageId::parse("cargo:crate-b").expect("valid id"),
                from: cargo_version("1.0.0"),
                to: cargo_version("1.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(crate_b_rel.clone())],
            },
        ],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();

    let Some(locked) = callisto_fixtures::locked::Locked::read_only_dir(&pkg_b_dir) else {
        return;
    };
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    drop(locked);

    assert!(
        matches!(result, Err(GraphError::ApplyPreflight { .. })),
        "an unwritable second manifest must stop the run before any write; got: {result:?}"
    );

    let crate_a_on_disk = std::fs::read_to_string(&crate_a_path).unwrap();
    assert!(
        !crate_a_on_disk.contains("version = \"1.1.0\""),
        "the first manifest must not be bumped when a later target cannot be written; got:\n{crate_a_on_disk}"
    );

    let crate_b_on_disk = std::fs::read_to_string(&crate_b_path).unwrap();
    assert_eq!(
        crate_b_on_disk, crate_b_original,
        "the unwritable manifest must be byte-for-byte unchanged"
    );
}

#[test]
#[cfg(unix)]
fn an_unwritable_later_rewrite_target_stops_the_run_before_any_manifest_is_written() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let crate_a_path = root.join("Cargo.toml");
    let crate_a_original = "[package]\nname = \"crate-a\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"\n";
    std::fs::write(&crate_a_path, crate_a_original).unwrap();

    let pkg_b_dir = root.join("pkg-b");
    std::fs::create_dir_all(&pkg_b_dir).unwrap();
    let crate_b_path = pkg_b_dir.join("Cargo.toml");
    let crate_b_original = "[package]\nname = \"crate-b\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"\n";
    std::fs::write(&crate_b_path, crate_b_original).unwrap();

    let crate_a_rel = PathBuf::from("Cargo.toml");
    let crate_b_rel = PathBuf::from("pkg-b/Cargo.toml");

    let plan = VersionPlan {
        rewrites: vec![
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(crate_a_rel.clone()),
                    name: "helper".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:helper").expect("valid id"),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(crate_b_rel.clone()),
                    name: "helper".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:helper").expect("valid id"),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
        ],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();

    let Some(locked) = callisto_fixtures::locked::Locked::read_only_dir(&pkg_b_dir) else {
        return;
    };
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    drop(locked);

    assert!(
        matches!(result, Err(GraphError::ApplyPreflight { .. })),
        "an unwritable second manifest must stop the run before any write; got: {result:?}"
    );

    let crate_a_on_disk = std::fs::read_to_string(&crate_a_path).unwrap();
    assert!(
        !crate_a_on_disk.contains("helper = \"^1.1.0\""),
        "the first manifest must not be rewritten when a later target cannot be written; got:\n{crate_a_on_disk}"
    );

    let crate_b_on_disk = std::fs::read_to_string(&crate_b_path).unwrap();
    assert_eq!(
        crate_b_on_disk, crate_b_original,
        "the unwritable manifest must be byte-for-byte unchanged"
    );
}

#[test]
fn classify_manifest_writes_partitions_by_path_with_correct_groups() {
    let bump_only = PathBuf::from("bump-only/Cargo.toml");
    let rewrites_only = PathBuf::from("rewrites-only/Cargo.toml");
    let both = PathBuf::from("both/Cargo.toml");

    fn spec(v: &str) -> callisto_model::DepSpec {
        callisto_model::DepSpec::Range(
            callisto_model::VersionReq::parse(v, callisto_model::Ecosystem::Cargo).unwrap(),
            v.to_string(),
        )
    }

    let plan = VersionPlan {
        bumps: vec![
            PlannedBump {
                package: PackageId::parse("cargo:bump-only").unwrap(),
                from: cargo_version("1.0.0"),
                to: cargo_version("1.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(bump_only.clone())],
            },
            PlannedBump {
                package: PackageId::parse("cargo:both").unwrap(),
                from: cargo_version("2.0.0"),
                to: cargo_version("2.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(both.clone())],
            },
        ],
        rewrites: vec![
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(rewrites_only.clone()),
                    name: "helper".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:helper").unwrap(),
                from: spec("^1.0.0"),
                to: spec("^1.1.0"),
            },
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(both.clone()),
                    name: "other".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:other").unwrap(),
                from: spec("^1.0.0"),
                to: spec("^1.1.0"),
            },
        ],
        ..Default::default()
    };

    let classification = classify_manifest_writes(&plan);

    assert!(classification.resolver_batched.is_empty());
    assert_eq!(classification.batched.len(), 3);

    let g = classification.batched.get(&bump_only).unwrap();
    assert_eq!(g.bump.as_ref().unwrap().1, cargo_version("1.1.0"));
    assert!(g.rewrite_indices.is_empty());

    let g = classification.batched.get(&rewrites_only).unwrap();
    assert!(g.bump.is_none());
    assert_eq!(g.rewrite_indices, vec![0]);

    let g = classification.batched.get(&both).unwrap();
    assert_eq!(g.bump.as_ref().unwrap().1, cargo_version("2.1.0"));
    assert_eq!(g.rewrite_indices, vec![1]);
}

#[test]
fn classify_manifest_writes_folds_hybrid_cargo_root_workspace_rewrites_into_manifest_group() {
    let p = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:root-pkg").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(p.clone())],
        }],
        rewrites: vec![
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(p.clone()),
                    name: "helper".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:helper").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::CargoWorkspaceDependency {
                        root_manifest: p.clone(),
                    },
                    name: "shared".to_string(),
                    kind: None,
                },
                dependency: PackageId::parse("cargo:shared").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
        ],
        ..Default::default()
    };

    let classification = classify_manifest_writes(&plan);
    assert!(classification.resolver_batched.is_empty());
    let group = classification.batched.get(&p).expect("hybrid root must be in batched");
    assert_eq!(group.bump.as_ref().unwrap().1, cargo_version("1.1.0"));
    assert_eq!(group.rewrite_indices, vec![0]);
    assert_eq!(group.workspace_rewrite_indices, vec![1]);
}

/// A batched group's bump succeeds, but the second of two
/// rewrites for the same path fails. Neither the bump nor the first
/// rewrite may land on disk, since persist() for the group is never
/// reached -- proven by unchanged on-disk bytes (if persist() had
/// run, it would have written the mutated document). Deliberately not
/// asserting `persist_call_count()` here: `PERSIST_CALL_COUNT` is a
/// process-global counter shared with several non-`#[serial]` sibling
/// tests in this module, so an exact count would be racy under plain
/// multi-threaded `cargo test` (see
/// `persist_call_count_test.rs`/`apply_persist_open_count_test.rs` for
/// the isolated integration binaries where such assertions belong).
#[test]
fn batched_group_rewrite_failure_leaves_bump_and_first_rewrite_unpersisted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    let original = "[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"\n";
    std::fs::write(&cargo_toml_path, original).unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        rewrites: vec![
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(manifest_rel.clone()),
                    name: "helper".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:helper").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(manifest_rel.clone()),
                    name: "nonexistent-dep".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:nonexistent-dep").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
        ],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);

    assert!(
        matches!(
            result,
            Err(GraphError::Manifest(
                callisto_model::ManifestError::DependencyNotFound { .. }
            ))
        ),
        "second rewrite's missing dependency must propagate; got: {result:?}"
    );

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert_eq!(
            on_disk, original,
            "all-or-nothing: neither the bump nor the first rewrite may be persisted when a later rewrite in the same group fails"
        );
}

/// `classify_manifest_writes`' `BTreeMap<PathBuf, _>` iteration
/// order -- not `plan.bumps`' encounter order -- determines which
/// batched group is processed first. b-crate's bump is listed first in
/// the plan but a-crate sorts first as a path, so a-crate's group must
/// be fully persisted before b-crate's group (whose persist fails) is
/// even attempted.
#[test]
#[cfg(unix)]
fn an_unwritable_later_batched_group_stops_the_run_before_the_first_group_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let a_dir = root.join("a-crate");
    std::fs::create_dir_all(&a_dir).unwrap();
    let a_path = a_dir.join("Cargo.toml");
    let a_original = "[package]\nname = \"crate-a\"\nversion = \"1.0.0\"\nedition = \"2021\"\n";
    std::fs::write(&a_path, a_original).unwrap();

    let b_dir = root.join("b-crate");
    std::fs::create_dir_all(&b_dir).unwrap();
    let b_path = b_dir.join("Cargo.toml");
    let b_original = "[package]\nname = \"crate-b\"\nversion = \"1.0.0\"\nedition = \"2021\"\n";
    std::fs::write(&b_path, b_original).unwrap();

    let a_rel = PathBuf::from("a-crate/Cargo.toml");
    let b_rel = PathBuf::from("b-crate/Cargo.toml");

    // b-crate's PlannedBump is listed FIRST and a-crate's SECOND, deliberately
    // reversed from lexicographic path order, so plan-encounter order and
    // BTreeMap path order disagree -- see this task's own reasoning.
    let plan = VersionPlan {
        bumps: vec![
            PlannedBump {
                package: PackageId::parse("cargo:crate-b").unwrap(),
                from: cargo_version("1.0.0"),
                to: cargo_version("1.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(b_rel.clone())],
            },
            PlannedBump {
                package: PackageId::parse("cargo:crate-a").unwrap(),
                from: cargo_version("1.0.0"),
                to: cargo_version("1.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(a_rel.clone())],
            },
        ],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();

    let Some(locked) = callisto_fixtures::locked::Locked::read_only_dir(&b_dir) else {
        return;
    };
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    drop(locked);

    assert!(
        matches!(result, Err(GraphError::ApplyPreflight { .. })),
        "b-crate cannot be written, so the run must stop before a-crate is touched; got: {result:?}"
    );

    let a_on_disk = std::fs::read_to_string(&a_path).unwrap();
    assert_eq!(
        a_on_disk, a_original,
        "a-crate sorts first but must stay unchanged when a later target cannot be written"
    );

    let b_on_disk = std::fs::read_to_string(&b_path).unwrap();
    assert_eq!(b_on_disk, b_original, "b-crate must be byte-for-byte unchanged");
}

#[test]
fn batched_group_applies_bump_and_multiple_rewrites_preserving_untouched_formatting() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    let original = "# top comment\n[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"  # inline comment\nother = \"2.0.0\"\n";
    std::fs::write(&cargo_toml_path, original).unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:my-crate").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(manifest_rel.clone())],
        }],
        rewrites: vec![
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(manifest_rel.clone()),
                    name: "helper".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:helper").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
            crate::cascade::SpecRewrite {
                key: crate::cascade::RewriteKey {
                    locator: Default::default(),
                    target: DepWriteTarget::Manifest(manifest_rel.clone()),
                    name: "other".to_string(),
                    kind: Some(callisto_model::DepKind::Runtime),
                },
                dependency: PackageId::parse("cargo:other").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^2.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^2.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^2.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^2.1.0".to_string(),
                ),
            },
        ],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    assert!(result.is_ok(), "apply_version_plan should succeed: {result:?}");

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(on_disk.contains("version = \"1.1.0\""));
    assert!(on_disk.contains("helper = \"^1.1.0\"  # inline comment"));
    assert!(on_disk.contains("other = \"^2.1.0\""));
    assert!(on_disk.starts_with("# top comment\n"));
}

#[test]
fn rewrite_indices_within_one_group_apply_in_plan_rewrites_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    let original = "[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nhelper = \"1.0.0\"\n";
    std::fs::write(&cargo_toml_path, original).unwrap();

    let manifest_rel = PathBuf::from("Cargo.toml");
    let key = crate::cascade::RewriteKey {
        locator: Default::default(),
        target: DepWriteTarget::Manifest(manifest_rel.clone()),
        name: "helper".to_string(),
        kind: Some(callisto_model::DepKind::Runtime),
    };
    let plan = VersionPlan {
        rewrites: vec![
            crate::cascade::SpecRewrite {
                key: key.clone(),
                dependency: PackageId::parse("cargo:helper").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.0.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.0.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
            },
            crate::cascade::SpecRewrite {
                key: key.clone(),
                dependency: PackageId::parse("cargo:helper").unwrap(),
                from: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.1.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.1.0".to_string(),
                ),
                to: callisto_model::DepSpec::Range(
                    callisto_model::VersionReq::parse("^1.2.0", callisto_model::Ecosystem::Cargo).unwrap(),
                    "^1.2.0".to_string(),
                ),
            },
        ],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);
    assert!(result.is_ok(), "apply_version_plan should succeed: {result:?}");

    let on_disk = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(
            on_disk.contains("helper = \"^1.2.0\""),
            "final on-disk spec must reflect the SECOND same-RewriteKey entry's `to` value, proving rewrite_indices iterate in plan.rewrites order; got:\n{on_disk}"
        );
}

#[test]
fn snapshot_transient_mode_mutates_manifests_but_suppresses_changelogs_changesets_and_git_staging() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cargo_toml_path = root.join("Cargo.toml");
    std::fs::write(
        &cargo_toml_path,
        "[package]\nname = \"my-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();

    let changelog_path = root.join("CHANGELOG.md");
    std::fs::write(&changelog_path, "# Changelog\n").unwrap();

    let changeset_dir = root.join(".changeset");
    std::fs::create_dir_all(&changeset_dir).unwrap();
    let changeset_file = changeset_dir.join("test-change.md");
    std::fs::write(&changeset_file, "---\n\"my-crate\": patch\n---\nSome fix\n").unwrap();

    let calls: CallLog = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let runner = RecordingRunner {
        calls: std::sync::Arc::clone(&calls),
        version: "",
    };

    let pkg = PackageId::parse("cargo:my-crate").unwrap();
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: pkg.clone(),
            from: cargo_version("1.0.0"),
            to: cargo_version("0.0.0-snapshot-abc1234"),
            severity: Severity::Patch,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(PathBuf::from("Cargo.toml"))],
        }],
        changelog_writes: vec![crate::plan::ChangelogWrite {
            changelog_path: PathBuf::from("CHANGELOG.md"),
            input: crate::changelog::ChangelogInput {
                style: Default::default(),
                package: pkg,
                to: Some(cargo_version("0.0.0-snapshot-abc1234")),
                entries: vec![crate::changelog::ChangelogEntry {
                    severity: Severity::Patch,
                    source: crate::changelog::ChangeSource::Changeset {
                        filename: "test-change.md".to_string(),
                        summary: "Some fix".to_string(),
                    },
                }],
            },
        }],
        consumed_changesets: vec![PathBuf::from(".changeset/test-change.md")],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions {
        refresh_lockfiles: false,
        transient: true,
    };

    let result = apply_version_plan(root, &plan, &runner, &opts, &permit).expect("apply succeeded");

    // 1. Manifests ARE mutated to the snapshot version
    let manifest_content = std::fs::read_to_string(&cargo_toml_path).unwrap();
    assert!(manifest_content.contains("version = \"0.0.0-snapshot-abc1234\""));

    // 2. Changelogs are NOT modified
    let changelog_content = std::fs::read_to_string(&changelog_path).unwrap();
    assert_eq!(changelog_content, "# Changelog\n");

    // 3. Changeset file is NOT deleted
    assert!(
        changeset_file.exists(),
        "changeset must not be deleted in transient mode"
    );

    // 4. Git staging commands were NOT executed
    let recorded = calls.lock().unwrap();
    let git_staging_calls: Vec<_> = recorded
        .iter()
        .filter(|(prog, args)| {
            prog == "git"
                && (args.first().map(|s| s.as_str()) == Some("add") || args.first().map(|s| s.as_str()) == Some("rm"))
        })
        .collect();
    assert!(
        git_staging_calls.is_empty(),
        "transient mode must not execute git add / git rm: {git_staging_calls:?}"
    );

    // 5. Outcome staged list is empty
    assert!(result.staged.is_empty(), "transient mode outcome staged must be empty");
}

#[test]
fn apply_version_plan_executes_platform_writes_and_optional_dep_updates() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let parent_pkg_path = root.join("package.json");
    std::fs::write(
        &parent_pkg_path,
        r#"{"name": "my-parent", "version": "1.0.0", "optionalDependencies": {"@my-scope/platform-linux": "1.0.0"}}"#,
    )
    .unwrap();

    std::fs::create_dir_all(root.join("platform")).unwrap();
    let platform_pkg_path = root.join("platform/package.json");
    std::fs::write(
        &platform_pkg_path,
        r#"{"name": "@my-scope/platform-linux", "version": "1.0.0"}"#,
    )
    .unwrap();

    let plan = VersionPlan {
        platform_writes: vec![crate::plan::PlatformWrite {
            manifest: PathBuf::from("platform/package.json"),
            version: cargo_version("1.1.0"),
            from: cargo_version("1.0.0"),
        }],
        optional_dep_updates: vec![crate::plan::OptionalDepUpdate {
            manifest: PathBuf::from("package.json"),
            updates: vec![("@my-scope/platform-linux".to_string(), cargo_version("1.1.0"))],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();

    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit).expect("apply succeeded");

    let platform_content = std::fs::read_to_string(&platform_pkg_path).unwrap();
    assert!(
        platform_content.contains("\"version\": \"1.1.0\"") || platform_content.contains("\"version\":\"1.1.0\""),
        "platform manifest version must be updated to 1.1.0: {platform_content}"
    );

    let parent_content = std::fs::read_to_string(&parent_pkg_path).unwrap();
    assert!(
        parent_content.contains("\"@my-scope/platform-linux\": \"1.1.0\"")
            || parent_content.contains("\"@my-scope/platform-linux\":\"1.1.0\""),
        "parent optionalDependencies must be updated: {parent_content}"
    );

    assert!(result.staged.contains(&PathBuf::from("platform/package.json")));
    assert!(result.staged.contains(&PathBuf::from("package.json")));
}

/// A `platform_writes` entry whose `from` does not match the
/// actual on-disk `current_version()` of the platform manifest (drift)
/// must cause `apply_version_plan` to return
/// `Err(GraphError::UnexpectedManifestVersion { .. })` with the correct
/// fields, and the platform manifest must be left byte-for-byte
/// untouched on disk.
#[test]
fn platform_write_drift_returns_unexpected_manifest_version_and_leaves_manifest_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    std::fs::create_dir_all(root.join("platform")).unwrap();
    let platform_pkg_path = root.join("platform/package.json");
    let original_content = r#"{"name": "@my-scope/platform-linux", "version": "9.9.9"}"#.to_string();
    std::fs::write(&platform_pkg_path, &original_content).unwrap();

    let plan = VersionPlan {
        platform_writes: vec![crate::plan::PlatformWrite {
            manifest: PathBuf::from("platform/package.json"),
            version: cargo_version("1.1.0"),
            from: cargo_version("1.0.0"),
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();

    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit);

    match result {
        Err(GraphError::UnexpectedManifestVersion {
            path,
            expected_from,
            expected_to,
            found,
        }) => {
            assert_eq!(path, PathBuf::from("platform/package.json"));
            assert_eq!(expected_from.render(), "1.0.0");
            assert_eq!(expected_to.render(), "1.1.0");
            assert_eq!(found.render(), "9.9.9");
        }
        other => panic!("expected Err(GraphError::UnexpectedManifestVersion), got: {other:?}"),
    }

    let platform_content_after = std::fs::read_to_string(&platform_pkg_path).unwrap();
    assert_eq!(
        platform_content_after, original_content,
        "drifted platform manifest must be left byte-for-byte untouched"
    );
}

/// A `platform_writes` entry whose `from` does not match the
/// on-disk `current_version()`, but the on-disk version already equals
/// the target `version` (idempotent retry after a prior interrupted
/// apply), must succeed without rewriting the manifest, and the path
/// must still be pushed into the staged set.
#[test]
fn platform_write_idempotent_retry_when_already_at_target_succeeds_without_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    std::fs::create_dir_all(root.join("platform")).unwrap();
    let platform_pkg_path = root.join("platform/package.json");
    std::fs::write(
        &platform_pkg_path,
        r#"{"name": "@my-scope/platform-linux", "version": "1.1.0"}"#,
    )
    .unwrap();

    let plan = VersionPlan {
        platform_writes: vec![crate::plan::PlatformWrite {
            manifest: PathBuf::from("platform/package.json"),
            version: cargo_version("1.1.0"),
            from: cargo_version("1.0.0"),
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();

    let result = apply_version_plan(root, &plan, &NoopRunner, &opts, &permit)
        .expect("idempotent retry when already at target must succeed");

    let platform_content = std::fs::read_to_string(&platform_pkg_path).unwrap();
    assert!(
        platform_content.contains("\"version\": \"1.1.0\"") || platform_content.contains("\"version\":\"1.1.0\""),
        "manifest already at target must remain at target: {platform_content}"
    );

    assert!(
        result.staged.contains(&PathBuf::from("platform/package.json")),
        "idempotent-retry path must still be staged: {:?}",
        result.staged
    );
}

/// A plan with `bumps` empty but a `platform_writes` entry
/// pointing at an npm-ecosystem manifest must still stage the npm
/// lockfile present on disk. `active_ecosystems` must not derive
/// solely from `plan.bumps`, or an npm lockfile goes unstaged when
/// only `platform_writes` touch npm. It must also refresh, since the
/// npm ecosystem is active regardless of which plan section triggered it.
#[test]
fn platform_writes_only_plan_stages_and_refreshes_npm_lockfile() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    std::fs::create_dir_all(root.join("platform")).unwrap();
    let platform_pkg_path = root.join("platform/package.json");
    std::fs::write(
        &platform_pkg_path,
        r#"{"name": "@my-scope/platform-linux", "version": "1.0.0"}"#,
    )
    .unwrap();
    std::fs::write(root.join("package-lock.json"), "{}").unwrap();

    let plan = VersionPlan {
        platform_writes: vec![crate::plan::PlatformWrite {
            manifest: PathBuf::from("platform/package.json"),
            version: cargo_version("1.1.0"),
            from: cargo_version("1.0.0"),
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };

    let outcome =
        apply_version_plan(root, &plan, &NoopRunner, &opts, &permit).expect("apply_version_plan should succeed");

    assert!(
        outcome.staged.contains(&PathBuf::from("package-lock.json")),
        "npm lockfile must be staged when a platform_writes-only plan touches an npm manifest; staged: {:?}",
        outcome.staged
    );
    let has_npm_refresh = outcome
        .lockfile_refresh_results
        .as_ref()
        .is_some_and(|results| results.iter().any(|r| r.filename.as_os_str() == "package-lock.json"));
    assert!(
        has_npm_refresh,
        "npm entry must appear in lockfile_refresh_results when the npm ecosystem is active: {:?}",
        outcome.lockfile_refresh_results
    );
}

/// Same as the Cargo byte-identity check, but the npm manifest is touched via
/// `optional_dep_updates` instead of `platform_writes`.
#[test]
fn optional_dep_updates_only_plan_stages_and_refreshes_npm_lockfile() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();

    let parent_pkg_path = root.join("package.json");
    std::fs::write(
        &parent_pkg_path,
        r#"{"name": "my-parent", "version": "1.0.0", "optionalDependencies": {"@my-scope/platform-linux": "1.0.0"}}"#,
    )
    .unwrap();
    std::fs::write(root.join("package-lock.json"), "{}").unwrap();

    let plan = VersionPlan {
        optional_dep_updates: vec![crate::plan::OptionalDepUpdate {
            manifest: PathBuf::from("package.json"),
            updates: vec![("@my-scope/platform-linux".to_string(), cargo_version("1.1.0"))],
        }],
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };

    let outcome =
        apply_version_plan(root, &plan, &NoopRunner, &opts, &permit).expect("apply_version_plan should succeed");

    assert!(
        outcome.staged.contains(&PathBuf::from("package-lock.json")),
        "npm lockfile must be staged when an optional_dep_updates-only plan touches an npm manifest; staged: {:?}",
        outcome.staged
    );
    let has_npm_refresh = outcome
        .lockfile_refresh_results
        .as_ref()
        .is_some_and(|results| results.iter().any(|r| r.filename.as_os_str() == "package-lock.json"));
    assert!(
        has_npm_refresh,
        "npm entry must appear in lockfile_refresh_results when the npm ecosystem is active: {:?}",
        outcome.lockfile_refresh_results
    );
}

/// A `pre_state_update` write must land at `plan.pre_json_path`, not a `.changeset` default guessed elsewhere.
#[test]
fn pre_state_update_writes_to_plan_pre_json_path_not_hardcoded_default() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let pre_state = callisto_model::format::PreState::entering("beta", Vec::new());
    let plan = VersionPlan {
        pre_state_update: Some(pre_state),
        pre_json_path: PathBuf::from("changes/pre.json"),
        pre_json_original_text: None,
        ..Default::default()
    };

    let permit = ApplyPermit::force_for_tests();
    let opts = ApplyOptions::default();
    apply_version_plan(root, &plan, &NoopRunner, &opts, &permit).expect("apply_version_plan should succeed");

    assert!(
        root.join("changes/pre.json").exists(),
        "pre.json must be written at the configured changesets dir (changes/pre.json)"
    );
    assert!(
        !root.join(".changeset/pre.json").exists(),
        "pre.json must NOT fall back to the hardcoded .changeset default"
    );
}

fn range_rewrite(target: DepWriteTarget, name: &str, from: &str, to: &str) -> crate::cascade::SpecRewrite {
    let spec = |text: &str| {
        callisto_model::DepSpec::Range(
            callisto_model::VersionReq::parse(text, callisto_model::Ecosystem::Cargo).unwrap(),
            text.to_string(),
        )
    };
    crate::cascade::SpecRewrite {
        key: crate::cascade::RewriteKey {
            locator: Default::default(),
            target,
            name: name.to_string(),
            kind: Some(callisto_model::DepKind::Runtime),
        },
        dependency: PackageId::parse(&format!("cargo:{name}")).unwrap(),
        from: spec(from),
        to: spec(to),
    }
}

fn planned_bump(package: &str, from: &str, to: &str, writes: Vec<VersionWriteTarget>) -> PlannedBump {
    PlannedBump {
        package: PackageId::parse(package).unwrap(),
        from: cargo_version(from),
        to: cargo_version(to),
        severity: Severity::Minor,
        governed_by: None,
        trigger: None,
        writes,
    }
}

fn step_name(step: &WriteStep<'_>) -> String {
    match step {
        WriteStep::Manifest { path, .. } => format!("manifest {}", path.display()),
        WriteStep::WorkspaceRoot { root_manifest, .. } => format!("workspace-root {}", root_manifest.display()),
        WriteStep::PlatformVersion(write) => format!("platform {}", write.manifest.display()),
        WriteStep::OptionalDependencies(update) => format!("optional {}", update.manifest.display()),
    }
}

/// A hybrid Cargo workspace root (`[package]` + `[workspace.dependencies]`) applies every edit through one `CargoToml`
/// handle while a virtual workspace root (`[workspace]` only) uses `WorkspaceCargoResolver`.
#[test]
fn hybrid_and_virtual_cargo_roots_keep_every_edit_in_one_step_each() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hybrid = "[workspace]\nmembers = [\"lib\"]\n\n[workspace.dependencies]\nhelper = \"1.0.0\"\n\n[package]\nname = \"app\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nother = \"1.0.0\"\n";
    let virtual_root = "[workspace]\nmembers = []\n\n[workspace.dependencies]\nshared = \"2.0.0\"\n";
    let plain = "[package]\nname = \"plain\"\nversion = \"3.0.0\"\nedition = \"2021\"\n";
    std::fs::create_dir_all(root.join("ws2")).unwrap();
    std::fs::create_dir_all(root.join("plain")).unwrap();
    std::fs::write(root.join("Cargo.toml"), hybrid).unwrap();
    std::fs::write(root.join("ws2/Cargo.toml"), virtual_root).unwrap();
    std::fs::write(root.join("plain/Cargo.toml"), plain).unwrap();

    let top = PathBuf::from("Cargo.toml");
    let ws2 = PathBuf::from("ws2/Cargo.toml");
    let plan = VersionPlan {
        bumps: vec![
            planned_bump(
                "cargo:app",
                "1.0.0",
                "1.1.0",
                vec![VersionWriteTarget::Manifest(top.clone())],
            ),
            planned_bump(
                "cargo:plain",
                "3.0.0",
                "3.1.0",
                vec![VersionWriteTarget::Manifest(PathBuf::from("plain/Cargo.toml"))],
            ),
        ],
        rewrites: vec![
            range_rewrite(DepWriteTarget::Manifest(top.clone()), "other", "^1.0.0", "^1.1.0"),
            range_rewrite(
                DepWriteTarget::CargoWorkspaceDependency {
                    root_manifest: top.clone(),
                },
                "helper",
                "^1.0.0",
                "^1.1.0",
            ),
            range_rewrite(
                DepWriteTarget::CargoWorkspaceDependency {
                    root_manifest: ws2.clone(),
                },
                "shared",
                "^2.0.0",
                "^2.1.0",
            ),
        ],
        ..Default::default()
    };

    let classification = classify_manifest_writes(&plan);
    let steps: Vec<String> = write_steps(&plan, &classification).iter().map(step_name).collect();
    assert_eq!(
        steps,
        [
            "manifest Cargo.toml",
            "manifest plain/Cargo.toml",
            "workspace-root ws2/Cargo.toml",
        ]
    );

    let diffs = preview_version_plan(root, &plan).unwrap();
    assert_eq!(diffs.len(), 3);
    assert_eq!(
        diffs.iter().find(|d| d.path == top).unwrap().proposed,
        hybrid
            .replace("version = \"1.0.0\"", "version = \"1.1.0\"")
            .replace("helper = \"1.0.0\"", "helper = \"^1.1.0\"")
            .replace("other = \"1.0.0\"", "other = \"^1.1.0\"")
    );

    let permit = ApplyPermit::force_for_tests();
    let outcome = apply_version_plan(root, &plan, &NoopRunner, &ApplyOptions::default(), &permit).unwrap();

    assert_eq!(
        std::fs::read_to_string(root.join("Cargo.toml")).unwrap(),
        hybrid
            .replace("version = \"1.0.0\"", "version = \"1.1.0\"")
            .replace("helper = \"1.0.0\"", "helper = \"^1.1.0\"")
            .replace("other = \"1.0.0\"", "other = \"^1.1.0\"")
    );
    assert_eq!(
        std::fs::read_to_string(root.join("ws2/Cargo.toml")).unwrap(),
        virtual_root.replace("shared = \"2.0.0\"", "shared = \"^2.1.0\"")
    );
    assert_eq!(
        std::fs::read_to_string(root.join("plain/Cargo.toml")).unwrap(),
        plain.replace("3.0.0", "3.1.0")
    );
    let staged: Vec<String> = outcome.staged.iter().map(|path| path.display().to_string()).collect();
    assert_eq!(staged, ["Cargo.toml", "plain/Cargo.toml", "ws2/Cargo.toml"]);
}

/// A path that cannot be looked up is neither staged as present nor reported as deleted.
#[test]
fn a_path_that_cannot_be_looked_up_is_an_error_not_a_deletion() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    std::fs::create_dir(&ws).unwrap();
    std::fs::write(ws.join("Cargo.toml"), "").unwrap();
    assert!(path_exists(&ws, Path::new("Cargo.toml")).unwrap());
    assert!(!path_exists(&ws, Path::new("missing.toml")).unwrap());
    let Some(_locked) = callisto_fixtures::locked::Locked::unreadable(&ws) else {
        return;
    };
    assert!(matches!(
        path_exists(&ws, Path::new("Cargo.toml")),
        Err(GraphError::ApplyIo { .. })
    ));
}

/// Records each command with the directory it ran in.
struct CwdRunner(std::sync::Mutex<Vec<(String, Vec<String>, PathBuf)>>);

impl CommandRunner for CwdRunner {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        self.0.lock().unwrap().push((
            program.to_string(),
            args.iter().map(|arg| arg.to_string()).collect(),
            cwd.to_path_buf(),
        ));
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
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

fn write_file(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn cargo_bump(name: &str, from: &str, to: &str, writes: Vec<VersionWriteTarget>) -> PlannedBump {
    PlannedBump {
        package: PackageId::parse(&format!("cargo:{name}")).expect("valid package id"),
        from: cargo_version(from),
        to: cargo_version(to),
        severity: Severity::Minor,
        governed_by: None,
        trigger: None,
        writes,
    }
}

/// Each Cargo workspace a plan writes into has its own lockfile, refreshed in its own directory and staged beside it.
#[test]
fn a_cargo_workspace_below_the_root_refreshes_and_stages_its_own_lockfile() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    write_file(root, "native/Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
    write_file(
        root,
        "native/crates/a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.3.0\"\n",
    );
    write_file(root, "native/Cargo.lock", "# lock");
    write_file(root, "Cargo.lock", "# unrelated lock at the repository root");

    let plan = VersionPlan {
        bumps: vec![cargo_bump(
            "a",
            "0.3.0",
            "0.4.0",
            vec![VersionWriteTarget::Manifest(PathBuf::from(
                "native/crates/a/Cargo.toml",
            ))],
        )],
        ..Default::default()
    };
    let runner = CwdRunner(Default::default());
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    let outcome = apply_version_plan(root, &plan, &runner, &opts, &ApplyPermit::force_for_tests()).unwrap();

    let calls = runner.0.lock().unwrap().clone();
    let updates: Vec<_> = calls.iter().filter(|(program, ..)| program == "cargo").collect();
    assert_eq!(updates.len(), 1, "{calls:?}");
    assert_eq!(updates[0].1, ["update", "--workspace"]);
    assert_eq!(updates[0].2, root.join("native"));

    let refreshed = outcome.lockfile_refresh_results.expect("a refresh ran");
    assert_eq!(refreshed.len(), 1);
    assert_eq!(refreshed[0].filename, Path::new("native/Cargo.lock"));
    assert!(
        outcome.staged.contains(&PathBuf::from("native/Cargo.lock")),
        "{:?}",
        outcome.staged
    );
    assert!(
        !outcome.staged.contains(&PathBuf::from("Cargo.lock")),
        "{:?}",
        outcome.staged
    );
}

/// Two workspaces in one plan are refreshed once each, however many of their manifests are written; a package outside
/// any workspace is a workspace of its own.
#[test]
fn touched_cargo_workspaces_names_each_workspace_once() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    write_file(root, "native/Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
    write_file(
        root,
        "native/crates/a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.3.0\"\n",
    );
    write_file(
        root,
        "native/crates/b/Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\n",
    );
    write_file(
        root,
        "tools/loose/Cargo.toml",
        "[package]\nname = \"loose\"\nversion = \"1.0.0\"\n",
    );

    let manifest = |path: &str| vec![VersionWriteTarget::Manifest(PathBuf::from(path))];
    let plan = VersionPlan {
        bumps: vec![
            cargo_bump("a", "0.3.0", "0.4.0", manifest("native/crates/a/Cargo.toml")),
            cargo_bump("b", "0.1.0", "0.1.1", manifest("native/crates/b/Cargo.toml")),
            cargo_bump("loose", "1.0.0", "1.1.0", manifest("tools/loose/Cargo.toml")),
        ],
        ..Default::default()
    };
    let workspaces = touched_cargo_workspaces(root, &plan).unwrap();
    assert_eq!(
        workspaces.into_iter().collect::<Vec<_>>(),
        [
            PathBuf::from("native/Cargo.toml"),
            PathBuf::from("tools/loose/Cargo.toml")
        ]
    );
}

fn bump_of(id: &str, from: &str, to: &str, manifest: &str) -> PlannedBump {
    let grammar = if id.starts_with("pypi:") {
        VersionGrammar::Pep440
    } else {
        VersionGrammar::SemVer
    };
    let version = |raw: &str| Version::parse(raw, grammar).expect("valid version");
    PlannedBump {
        package: PackageId::parse(id).expect("valid package id"),
        from: version(from),
        to: version(to),
        severity: Severity::Minor,
        governed_by: None,
        trigger: None,
        writes: vec![VersionWriteTarget::Manifest(PathBuf::from(manifest))],
    }
}

/// An npm workspace below the root has its own lockfile, which is the one refreshed and staged; the root's is left alone.
#[test]
fn a_nested_npm_workspace_refreshes_and_stages_the_lockfile_nearest_to_its_package() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    write_file(
        root,
        "web/package.json",
        r#"{"name":"web-root","private":true,"workspaces":["packages/*"]}"#,
    );
    write_file(root, "web/packages/a/package.json", r#"{"name":"a","version":"1.0.0"}"#);
    write_file(root, "web/package-lock.json", "{}");
    write_file(root, "package-lock.json", "{}");

    let plan = VersionPlan {
        bumps: vec![bump_of("npm:a", "1.0.0", "1.1.0", "web/packages/a/package.json")],
        ..Default::default()
    };
    let runner = CwdRunner(Default::default());
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    let outcome = apply_version_plan(root, &plan, &runner, &opts, &ApplyPermit::force_for_tests()).unwrap();

    let calls = runner.0.lock().unwrap().clone();
    let installs: Vec<_> = calls.iter().filter(|(program, ..)| program == "npm").collect();
    assert_eq!(installs.len(), 1, "{calls:?}");
    assert_eq!(installs[0].2, root.join("web"));
    let refreshed = outcome.lockfile_refresh_results.expect("a refresh ran");
    assert_eq!(refreshed[0].filename, Path::new("web/package-lock.json"));
    assert!(
        outcome.staged.contains(&PathBuf::from("web/package-lock.json")),
        "{:?}",
        outcome.staged
    );
    assert!(
        !outcome.staged.contains(&PathBuf::from("package-lock.json")),
        "{:?}",
        outcome.staged
    );
}

/// A uv workspace below the root refreshes its own `uv.lock` in its own directory.
#[test]
fn a_nested_uv_workspace_refreshes_and_stages_its_own_lockfile() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    write_file(
        root,
        "py/pyproject.toml",
        "[tool.uv.workspace]\nmembers = [\"libs/*\"]\n",
    );
    write_file(
        root,
        "py/libs/a/pyproject.toml",
        "[project]\nname = \"a\"\nversion = \"1.0.0\"\n",
    );
    write_file(root, "py/uv.lock", "# lock");

    let plan = VersionPlan {
        bumps: vec![bump_of("pypi:a", "1.0.0", "1.1.0", "py/libs/a/pyproject.toml")],
        ..Default::default()
    };
    let runner = CwdRunner(Default::default());
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    let outcome = apply_version_plan(root, &plan, &runner, &opts, &ApplyPermit::force_for_tests()).unwrap();

    let calls = runner.0.lock().unwrap().clone();
    let locks: Vec<_> = calls.iter().filter(|(program, ..)| program == "uv").collect();
    assert_eq!(locks.len(), 1, "{calls:?}");
    assert_eq!(locks[0].2, root.join("py"));
    assert!(
        outcome.staged.contains(&PathBuf::from("py/uv.lock")),
        "{:?}",
        outcome.staged
    );
}

/// With no lockfile above the package at all, nothing is refreshed, as for a workspace without one.
#[test]
fn a_package_with_no_lockfile_above_it_refreshes_nothing() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let root = dir.path();
    write_file(root, "web/packages/a/package.json", r#"{"name":"a","version":"1.0.0"}"#);

    let plan = VersionPlan {
        bumps: vec![bump_of("npm:a", "1.0.0", "1.1.0", "web/packages/a/package.json")],
        ..Default::default()
    };
    let runner = CwdRunner(Default::default());
    let opts = ApplyOptions {
        refresh_lockfiles: true,
        transient: false,
    };
    let outcome = apply_version_plan(root, &plan, &runner, &opts, &ApplyPermit::force_for_tests()).unwrap();
    assert!(outcome.lockfile_refresh_results.is_none());
    assert!(runner.0.lock().unwrap().iter().all(|(program, ..)| program != "npm"));
}

/// With the note already moved, a resumed archive move succeeds only when the archive holds exactly the planned note.
#[test]
fn an_archive_move_already_made_is_accepted_only_for_the_planned_note() {
    let note = "---\ncargo/pkg: minor\n---\n\nA feature.\n";
    for (archived, accepted) in [(note, true), ("---\ncargo/pkg: major\n---\n\nSomething else.\n", false)] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".changeset/pre")).unwrap();
        std::fs::write(root.join(".changeset/pre/feature.md"), archived).unwrap();
        let plan = VersionPlan {
            archived_changesets: vec![crate::plan::ArchivedChangeset {
                from: PathBuf::from(".changeset/feature.md"),
                to: PathBuf::from(".changeset/pre/feature.md"),
                duplicate: false,
                text: note.to_string(),
            }],
            ..Default::default()
        };
        let runner = FailingGitRmRunner {
            calls: Default::default(),
        };
        let opts = ApplyOptions {
            refresh_lockfiles: false,
            transient: false,
        };
        let result = apply_version_plan(root, &plan, &runner, &opts, &ApplyPermit::force_for_tests());
        match (accepted, result) {
            (true, result) => assert!(
                !matches!(result, Err(GraphError::ApplyIo { ref path, .. }) if path.ends_with("feature.md")),
                "{result:?}"
            ),
            (false, Err(GraphError::ApplyIo { path, .. })) => assert_eq!(path, PathBuf::from(".changeset/feature.md")),
            (false, other) => panic!("a different archived note must refuse the move: {other:?}"),
        }
        assert_eq!(
            std::fs::read_to_string(root.join(".changeset/pre/feature.md")).unwrap(),
            archived
        );
    }
}

#[test]
fn preview_version_plan_computes_exact_diffs_in_memory_without_disk_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Mixed Cargo root: both a [workspace] with [workspace.dependencies] and a root [package].
    let root_cargo = "[workspace]\nmembers = [\"crates/lib\"]\nresolver = \"2\"\n\n\
        [workspace.dependencies]\nlib = { path = \"crates/lib\", version = \"^1.0.0\" }\n\n\
        [package]\nname = \"app\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n\
        [dependencies]\nlib = { workspace = true }\n";
    let lib_cargo = "[package]\nname = \"lib\"\nversion = \"1.0.0\"\nedition = \"2021\"\n";
    let changeset = "---\ncargo/app: minor\ncargo/lib: minor\n---\n\nAdd feature.\n";
    let archived_note = "---\ncargo/lib: patch\n---\n\nPre fix.\n";
    let pre_json = "{\r\n    \"mode\": \"pre\",\r\n    \"tag\": \"beta\",\r\n    \"initialVersions\": {},\r\n    \"changesets\": []\r\n}\r\n";

    std::fs::create_dir_all(root.join("crates/lib")).unwrap();
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join("Cargo.toml"), root_cargo).unwrap();
    std::fs::write(root.join("crates/lib/Cargo.toml"), lib_cargo).unwrap();
    std::fs::write(root.join(".changeset/feat.md"), changeset).unwrap();
    std::fs::write(root.join(".changeset/pre-fix.md"), archived_note).unwrap();
    std::fs::write(root.join(".changeset/pre.json"), pre_json).unwrap();

    let mut pre_state = callisto_model::format::parse_pre_json(pre_json).unwrap();
    pre_state.changesets_mut().unwrap().push("feat".to_string());

    let plan = VersionPlan {
        bumps: vec![
            PlannedBump {
                package: PackageId::parse("cargo:app").unwrap(),
                from: cargo_version("1.0.0"),
                to: cargo_version("1.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(PathBuf::from("Cargo.toml"))],
            },
            PlannedBump {
                package: PackageId::parse("cargo:lib").unwrap(),
                from: cargo_version("1.0.0"),
                to: cargo_version("1.1.0"),
                severity: Severity::Minor,
                governed_by: None,
                trigger: None,
                writes: vec![VersionWriteTarget::Manifest(PathBuf::from("crates/lib/Cargo.toml"))],
            },
        ],
        rewrites: vec![crate::cascade::SpecRewrite {
            key: crate::cascade::RewriteKey {
                locator: Default::default(),
                target: DepWriteTarget::CargoWorkspaceDependency {
                    root_manifest: PathBuf::from("Cargo.toml"),
                },
                name: "lib".to_string(),
                kind: Some(DepKind::Runtime),
            },
            dependency: PackageId::parse("cargo:lib").unwrap(),
            from: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.0.0", Ecosystem::Cargo).unwrap(),
                "^1.0.0".to_string(),
            ),
            to: callisto_model::DepSpec::Range(
                callisto_model::VersionReq::parse("^1.1.0", Ecosystem::Cargo).unwrap(),
                "^1.1.0".to_string(),
            ),
        }],
        changelog_writes: vec![crate::plan::ChangelogWrite {
            changelog_path: PathBuf::from("CHANGELOG.md"),
            input: crate::changelog::ChangelogInput {
                package: PackageId::parse("cargo:app").unwrap(),
                to: Some(cargo_version("1.1.0")),
                entries: vec![crate::changelog::ChangelogEntry {
                    severity: Severity::Minor,
                    source: crate::changelog::ChangeSource::Changeset {
                        filename: "feat".to_string(),
                        summary: "Add feature.".to_string(),
                    },
                }],
                style: Default::default(),
            },
        }],
        consumed_changesets: vec![PathBuf::from(".changeset/feat.md")],
        archived_changesets: vec![crate::plan::ArchivedChangeset {
            from: PathBuf::from(".changeset/pre-fix.md"),
            to: PathBuf::from(".changeset/pre/pre-fix.md"),
            duplicate: false,
            text: archived_note.to_string(),
        }],
        pre_state_update: Some(pre_state),
        pre_json_path: PathBuf::from(".changeset/pre.json"),
        pre_json_original_text: Some(pre_json.to_string()),
        ..Default::default()
    };

    let diffs = preview_version_plan(root, &plan).expect("preview must succeed");

    let paths: Vec<&Path> = diffs.iter().map(|d| d.path.as_path()).collect();
    assert_eq!(
        paths,
        vec![
            Path::new(".changeset/feat.md"),
            Path::new(".changeset/pre/pre-fix.md"),
            Path::new(".changeset/pre-fix.md"),
            Path::new(".changeset/pre.json"),
            Path::new("CHANGELOG.md"),
            Path::new("Cargo.toml"),
            Path::new("crates/lib/Cargo.toml"),
        ]
    );

    let by_path = |p: &str| diffs.iter().find(|d| d.path == Path::new(p)).unwrap();

    // Mixed root Cargo.toml reflects BOTH the member version bump AND the workspace dependency rewrite.
    let root_diff = by_path("Cargo.toml");
    assert!(
        root_diff.proposed.contains("version = \"1.1.0\""),
        "{}",
        root_diff.proposed
    );
    assert!(
        root_diff.proposed.contains("version = \"^1.1.0\""),
        "{}",
        root_diff.proposed
    );

    // Consumed changeset is deleted; archived note is moved.
    assert_eq!(by_path(".changeset/feat.md").proposed, "");
    assert_eq!(by_path(".changeset/pre-fix.md").proposed, "");
    assert_eq!(by_path(".changeset/pre/pre-fix.md").original, "");
    assert_eq!(by_path(".changeset/pre/pre-fix.md").proposed, archived_note);

    // Pre state preserves CRLF and 4-space indentation.
    assert!(by_path(".changeset/pre.json")
        .proposed
        .contains("\r\n    \"changesets\": [\r\n"));

    // Disk must remain completely untouched.
    assert_eq!(std::fs::read_to_string(root.join("Cargo.toml")).unwrap(), root_cargo);
    assert_eq!(
        std::fs::read_to_string(root.join("crates/lib/Cargo.toml")).unwrap(),
        lib_cargo
    );
    assert!(!root.join("CHANGELOG.md").exists());
    assert!(root.join(".changeset/feat.md").exists());
    assert!(!root.join(".changeset/pre/pre-fix.md").exists());
}

#[test]
fn preview_version_plan_omits_unchanged_files_and_handles_delete_pre_json() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let cargo = "[package]\nname = \"a\"\nversion = \"1.1.0\"\nedition = \"2021\"\n";
    let changelog = "# a\n\n## 1.1.0\n\n- Already there.\n";
    let pre_json = "{\"mode\":\"exit\",\"tag\":\"beta\",\"initialVersions\":{},\"changesets\":[]}\n";
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join("Cargo.toml"), cargo).unwrap();
    std::fs::write(root.join("CHANGELOG.md"), changelog).unwrap();
    std::fs::write(root.join(".changeset/pre.json"), pre_json).unwrap();

    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            package: PackageId::parse("cargo:a").unwrap(),
            from: cargo_version("1.0.0"),
            to: cargo_version("1.1.0"),
            severity: Severity::Minor,
            governed_by: None,
            trigger: None,
            writes: vec![VersionWriteTarget::Manifest(PathBuf::from("Cargo.toml"))],
        }],
        changelog_writes: vec![crate::plan::ChangelogWrite {
            changelog_path: PathBuf::from("CHANGELOG.md"),
            input: crate::changelog::ChangelogInput {
                package: PackageId::parse("cargo:a").unwrap(),
                to: Some(cargo_version("1.1.0")),
                entries: vec![crate::changelog::ChangelogEntry {
                    severity: Severity::Minor,
                    source: crate::changelog::ChangeSource::Changeset {
                        filename: "x".to_string(),
                        summary: "Already there.".to_string(),
                    },
                }],
                style: Default::default(),
            },
        }],
        delete_pre_json: Some(PathBuf::from(".changeset/pre.json")),
        ..Default::default()
    };

    let diffs = preview_version_plan(root, &plan).expect("preview must succeed");
    assert_eq!(diffs.len(), 1);
    assert_eq!(diffs[0].path, PathBuf::from(".changeset/pre.json"));
    assert_eq!(diffs[0].original, pre_json);
    assert_eq!(diffs[0].proposed, "");
}

/// A hung package manager must not hang `version`, so a refresh only ever runs with a deadline.
#[test]
fn lockfile_refresh_runs_with_a_deadline() {
    struct DeadlineOnly;
    impl CommandRunner for DeadlineOnly {
        fn run(&self, program: &str, _: &[&str], _: &Path) -> Result<CommandOutput, CommandError> {
            Err(CommandError::NotFound {
                program: format!("{program} without a deadline"),
            })
        }

        fn run_with_stdin(
            &self,
            program: &str,
            args: &[&str],
            cwd: &Path,
            _: &[u8],
        ) -> Result<CommandOutput, CommandError> {
            self.run(program, args, cwd)
        }

        fn run_with_timeout(
            &self,
            _: &str,
            _: &[&str],
            _: &Path,
            _: std::time::Duration,
        ) -> Result<CommandOutput, CommandError> {
            Ok(CommandOutput {
                exit_code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    let result = run_lockfile_refresh(&DeadlineOnly, Path::new("."), "Cargo.lock", "cargo", &["update"]);
    assert!(result.is_ok(), "{result:?}");
}
