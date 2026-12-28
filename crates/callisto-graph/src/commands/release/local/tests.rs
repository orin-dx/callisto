use std::path::Path;

use callisto_model::{Ecosystem, ReleaseInclusionReason, ReleasePackageId};

use super::*;
use crate::commands::release::capability::canonical_root;
use crate::commands::release::tests::{fixture, RealGitRunner};
use crate::ProjectLocator;

fn load_and_plan<L: ProjectLocator, R: CommandRunner>(
    root: &Path,
    locator: &L,
    runner: &R,
    selections: &[ReleasePackageId],
    mode: LocalReleaseSource,
) -> Result<Option<LocalReleasePlan>, GraphError> {
    let workspace = Workspace::load(canonical_root(root)?, locator, runner)?;
    plan_loaded_release(&workspace, selections, mode)
}
use crate::error::{ReleasePreconditionRequirement, ReleaseSelectionInvalidReason};

/// A runner whose `run_with_timeout` echoes live and whose `run_quiet` does not; both fail like an unreachable remote.
struct UnreachableRemote {
    used_live_echo: std::sync::atomic::AtomicBool,
}
impl UnreachableRemote {
    fn failure() -> callisto_model::CommandOutput {
        callisto_model::CommandOutput {
            exit_code: Some(128),
            stdout: String::new(),
            stderr: "fatal: unable to access 'https://example.invalid/r.git/'".to_owned(),
        }
    }
}
impl callisto_model::CommandRunner for UnreachableRemote {
    fn run(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        Ok(Self::failure())
    }
    fn run_with_timeout(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
        _timeout: std::time::Duration,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.used_live_echo.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(Self::failure())
    }
    fn run_quiet(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &Path,
        _timeout: std::time::Duration,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        Ok(Self::failure())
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

// An unreadable remote reports nothing, and git's own error never reaches the terminal.
#[test]
fn the_origin_tag_probe_is_quiet_when_the_remote_cannot_be_read() {
    use crate::commands::release::provider::tag::native_remote_tests::{Fixture, HOST};
    let fixture = Fixture::new();
    fixture.origin(&format!("{HOST}missing.git"));
    let remote = crate::commands::release::provider::tag::native_remote_tests::prepared_git_remote(
        &fixture.work(),
        &fixture.runner(),
    )
    .unwrap();
    let probe = OriginTagProbe {
        remote,
        cwd: fixture.work(),
        tags: std::collections::BTreeSet::from(["a@1.0.0".to_owned()]),
    };
    let runner = UnreachableRemote {
        used_live_echo: std::sync::atomic::AtomicBool::new(false),
    };
    assert!(probe.missing(&runner).is_empty());
    assert!(
        !runner.used_live_echo.load(std::sync::atomic::Ordering::SeqCst),
        "the probe must use run_quiet, not the live-echoing run_with_timeout"
    );
}

/// A tag one push destination lacks has not reached `origin`, even when another destination holds it.
#[test]
fn the_origin_tag_probe_reads_every_push_destination() {
    use crate::commands::release::provider::tag::native_remote_tests::{Fixture, HOST};
    let fixture = Fixture::new();
    fixture.origin(&format!("{HOST}fetch.git"));
    fixture.add_config("remote.origin.pushurl", &format!("{HOST}push.git"));
    fixture.add_config("remote.origin.pushurl", &format!("{HOST}wrong.git"));
    fixture.land("push.git", "HEAD");
    let runner = fixture.runner();
    let remote =
        crate::commands::release::provider::tag::native_remote_tests::prepared_git_remote(&fixture.work(), &runner)
            .unwrap();
    let probe = OriginTagProbe {
        remote,
        cwd: fixture.work(),
        tags: std::collections::BTreeSet::from(["v1".to_owned()]),
    };
    assert_eq!(probe.missing(&runner), ["v1"]);
}

fn git(root: &Path, args: &[&str]) {
    assert!(callisto_fixtures::git::git_command()
        .args(args)
        .current_dir(root)
        .status()
        .unwrap()
        .success());
}

fn plan(
    root: &Path,
    selections: &[ReleasePackageId],
    mode: LocalReleaseSource,
) -> Result<Option<ReleaseIntentV1>, GraphError> {
    load_and_plan(
        root,
        &crate::IgnoreWalkLocator::new(root),
        &RealGitRunner,
        selections,
        mode,
    )
    .map(|plan| plan.map(|plan| plan.intent))
}

#[test]
fn preview_without_origin_leaves_tags_unbound_and_the_run_refuses() {
    let (dir, _) = fixture();
    git(dir.path(), &["remote", "remove", "origin"]);
    let preview = load_and_plan(
        dir.path(),
        &crate::IgnoreWalkLocator::new(dir.path()),
        &RealGitRunner,
        &[],
        LocalReleaseSource::Preview,
    )
    .unwrap()
    .expect("unreleased");
    assert_eq!(preview.tags_unbound, Some(crate::error::OriginRefusal::NoPushUrl));
    assert!(preview
        .intent
        .operations()
        .iter()
        .any(|operation| operation.id().role == callisto_model::ReleaseOperationRole::Tag));
    assert!(matches!(
        plan(dir.path(), &[], LocalReleaseSource::Trusted).unwrap_err(),
        GraphError::UnsafeGitRemote { .. }
    ));
}

// The publish outlook says why tags cannot be pushed, for a missing and for a non-hosted `origin`.
#[test]
fn the_publish_outlook_names_why_tags_cannot_be_pushed() {
    for (set_origin, reason) in [
        (None, "no `origin` remote is configured"),
        (Some("/srv/git/repo.git"), "`origin` is not a hosted remote"),
    ] {
        let (dir, _) = fixture();
        match set_origin {
            None => git(dir.path(), &["remote", "remove", "origin"]),
            Some(url) => git(dir.path(), &["remote", "set-url", "origin", url]),
        };
        let preview = load_and_plan(
            dir.path(),
            &crate::IgnoreWalkLocator::new(dir.path()),
            &RealGitRunner,
            &[],
            LocalReleaseSource::Preview,
        )
        .unwrap();
        let crate::release_preview::PublishOutlook::Planned { notes, .. } =
            crate::release_preview::publish_outlook(Ok(preview))
        else {
            panic!("a plan with unbound tags is still planned");
        };
        assert!(
            notes.iter().any(|note| note.contains(reason)
                && note.contains("so tags cannot be pushed until `origin` is a hosted remote.")),
            "{notes:?}"
        );
    }
}

#[test]
fn preview_with_origin_binds_tags() {
    let (dir, _) = fixture();
    let preview = load_and_plan(
        dir.path(),
        &crate::IgnoreWalkLocator::new(dir.path()),
        &RealGitRunner,
        &[],
        LocalReleaseSource::Preview,
    )
    .unwrap()
    .unwrap();
    assert_eq!(preview.tags_unbound, None);
}

/// Real git, and a registry that never answers: every `cargo info` fails the way an unreachable network does.
struct DeadRegistry {
    lookups: std::sync::atomic::AtomicUsize,
}
impl callisto_model::CommandRunner for DeadRegistry {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        if program == "cargo" && args.contains(&"info") {
            self.lookups.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Ok(callisto_model::CommandOutput {
                exit_code: Some(101),
                stdout: String::new(),
                stderr: "error: failed to load source for dependency".to_owned(),
            });
        }
        RealGitRunner.run(program, args, cwd)
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        RealGitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

#[test]
fn an_unreachable_registry_costs_the_name_check_one_retry_and_does_not_stop_the_plan() {
    let (dir, _) = fixture();
    let runner = DeadRegistry {
        lookups: std::sync::atomic::AtomicUsize::new(0),
    };
    let preview = load_and_plan(
        dir.path(),
        &crate::IgnoreWalkLocator::new(dir.path()),
        &runner,
        &[],
        LocalReleaseSource::Preview,
    )
    .unwrap();
    assert!(preview.is_some());
    assert_eq!(runner.lookups.load(std::sync::atomic::Ordering::Relaxed), 2);
}

fn fixture_id() -> ReleasePackageId {
    ReleasePackageId::new(Ecosystem::Cargo, "release-fixture").unwrap()
}

fn head(root: &Path) -> String {
    RealGitRunner
        .run("git", &["rev-parse", "HEAD"], root)
        .unwrap()
        .stdout
        .trim()
        .to_owned()
}

#[test]
fn untagged_current_version_is_selected_as_unreleased() {
    let (dir, _) = fixture();
    let intent = plan(dir.path(), &[], LocalReleaseSource::Preview)
        .unwrap()
        .expect("unreleased");
    assert_eq!(intent.decision().entries().len(), 1);
    let entry = &intent.decision().entries()[0];
    assert_eq!(entry.package, fixture_id());
    assert_eq!(entry.target_version.render(), "1.2.3");
    assert_eq!(entry.reasons, vec![ReleaseInclusionReason::UnreleasedVersion]);
}

#[test]
fn a_tag_on_an_older_commit_means_nothing_to_release() {
    let (dir, _) = fixture();
    git(dir.path(), &["-c", "tag.gpgSign=false", "tag", "release-fixture@1.2.3"]);
    git(
        dir.path(),
        &[
            "-c",
            "commit.gpgSign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "later work",
        ],
    );
    assert!(plan(dir.path(), &[], LocalReleaseSource::Preview).unwrap().is_none());
    assert!(plan(dir.path(), &[], LocalReleaseSource::Trusted).unwrap().is_none());
}

#[test]
fn a_tag_on_head_without_the_rest_of_the_release_is_still_a_release() {
    let (dir, _) = fixture();
    git(dir.path(), &["-c", "tag.gpgSign=false", "tag", "release-fixture@1.2.3"]);
    for mode in [LocalReleaseSource::Preview, LocalReleaseSource::Trusted] {
        let plan = plan_offline(dir.path(), &[], mode)
            .unwrap()
            .expect("the tag alone does not finish the release");
        assert_eq!(plan.intent.decision().entries()[0].package, fixture_id(), "{mode:?}");
    }
}

/// A preview with no `origin` cannot observe anything, so it never calls a tagged release finished;
/// the run itself then fails for lack of a remote, as it does for any release.
#[test]
fn a_preview_without_origin_keeps_a_tagged_release_in_the_plan() {
    let dir = app_and_lib_repo();
    git(dir.path(), &["tag", "-a", "-m", "Release app@1.0.0", "app@1.0.0"]);
    git(dir.path(), &["remote", "remove", "origin"]);
    let plan = plan_offline(dir.path(), &[], LocalReleaseSource::Preview)
        .unwrap()
        .expect("an unobservable tagged release stays planned");
    assert_eq!(released_names(&plan), ["app", "lib"]);
    assert!(plan.tags_unbound.is_some());
}

/// Real git, except `ls-remote` answers "no such ref" and every other program is unavailable: a
/// provider observation never reaches the network, and counts as not satisfied.
struct OfflineRunner;
impl callisto_model::CommandRunner for OfflineRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        if program != "git" {
            return Err(callisto_model::CommandError::NotFound {
                program: program.to_owned(),
            });
        }
        if callisto_fixtures::git::subcommand(args) == Some("ls-remote") && !args.contains(&"--get-url") {
            return Ok(callisto_model::CommandOutput {
                exit_code: Some(0),
                stdout: String::new(),
                stderr: String::new(),
            });
        }
        RealGitRunner.run(program, args, cwd)
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        RealGitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

/// Crates `app` (depends on `lib`) and `lib`, both unreleased, with a GitHub `origin`, at a detached HEAD.
fn app_and_lib_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\"app\", \"lib\"]\n").unwrap();
    std::fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/app\"\npublish-to = [\"crates-io\"]\n\n[[package]]\nmatch = \"cargo/lib\"\npublish-to = [\"crates-io\"]\n",
    )
    .unwrap();
    for (name, dependencies) in [("app", "[dependencies]\nlib = { path = \"../lib\" }\n"), ("lib", "")] {
        std::fs::create_dir_all(root.join(name).join("src")).unwrap();
        std::fs::write(root.join(name).join("src/lib.rs"), "\n").unwrap();
        std::fs::write(
            root.join(name).join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\ndescription = \"t\"\nlicense = \"MIT\"\n{dependencies}"),
        )
        .unwrap();
    }
    callisto_fixtures::git::init_repo(root);
    git(
        root,
        &["remote", "add", "origin", "https://github.com/example/app-and-lib.git"],
    );
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "fixture"]);
    git(root, &["checkout", "--detach", "-q", "HEAD"]);
    dir
}

fn plan_offline(
    root: &Path,
    selections: &[ReleasePackageId],
    mode: LocalReleaseSource,
) -> Result<Option<LocalReleasePlan>, GraphError> {
    load_and_plan(
        root,
        &crate::IgnoreWalkLocator::new(root),
        &OfflineRunner,
        selections,
        mode,
    )
}

fn released_names(plan: &LocalReleasePlan) -> Vec<String> {
    plan.intent
        .decision()
        .entries()
        .iter()
        .map(|entry| entry.package.name().to_owned())
        .collect()
}

/// The tag operations run dependents first, so a failed push can leave only the dependent's tag behind.
/// The rerun finishes it together with the dependency that never got its tag.
#[test]
fn a_tagged_dependent_is_resumed_together_with_its_untagged_dependency() {
    let dir = app_and_lib_repo();
    git(dir.path(), &["tag", "-a", "-m", "Release app@1.0.0", "app@1.0.0"]);
    for mode in [LocalReleaseSource::Preview, LocalReleaseSource::Trusted] {
        let plan = plan_offline(dir.path(), &[], mode)
            .unwrap()
            .expect("unfinished release");
        assert_eq!(released_names(&plan), ["app", "lib"], "{mode:?}");
    }
}

#[test]
fn trusted_run_accepts_a_branch_and_records_head() {
    let (dir, _) = fixture();
    // fixture() already leaves HEAD detached on a pre-existing `main` (from
    // init_repo); this test reattaches to it rather than creating it.
    git(dir.path(), &["checkout", "-q", "main"]);
    let intent = plan(dir.path(), &[], LocalReleaseSource::Trusted)
        .unwrap()
        .expect("unreleased");
    assert_eq!(
        *intent.snapshot().source(),
        SourceIdentity::GitCommit {
            sha: callisto_model::CommitSha::parse(&head(dir.path())).unwrap()
        }
    );
    let validated = crate::commands::validate_local_release_intent(
        dir.path(),
        &crate::IgnoreWalkLocator::new(dir.path()),
        &RealGitRunner,
        intent.clone(),
    );
    assert!(validated.is_ok(), "{validated:?}");
    let error = crate::commands::validate_release_intent(
        dir.path(),
        &crate::IgnoreWalkLocator::new(dir.path()),
        &RealGitRunner,
        intent,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::DetachedHead
        }
    ));
}

fn validate<'a>(
    root: &Path,
    intent: ReleaseIntentV1,
) -> Result<crate::commands::ValidatedReleaseIntent<'a>, GraphError> {
    crate::commands::validate_local_release_intent(root, &crate::IgnoreWalkLocator::new(root), &RealGitRunner, intent)
}

/// A trusted intent for the fixture on `main`, validated.
fn validated_on_main(root: &Path) -> (ReleaseIntentV1, crate::commands::ValidatedReleaseIntent<'static>) {
    git(root, &["checkout", "-q", "main"]);
    let intent = plan(root, &[], LocalReleaseSource::Trusted)
        .unwrap()
        .expect("unreleased");
    let validated = validate(root, intent.clone()).unwrap();
    (intent, validated)
}

#[test]
fn an_intent_is_refused_once_the_repository_has_moved_past_the_commit_it_was_planned_at() {
    let (dir, _) = fixture();
    git(dir.path(), &["checkout", "-q", "main"]);
    let intent = plan(dir.path(), &[], LocalReleaseSource::Trusted)
        .unwrap()
        .expect("unreleased");
    std::fs::write(dir.path().join("NOTES.md"), "later\n").unwrap();
    git(dir.path(), &["add", "NOTES.md"]);
    git(dir.path(), &["commit", "-q", "-m", "later"]);

    let error = validate(dir.path(), intent).unwrap_err();
    assert!(matches!(error, GraphError::ReleaseIntentStale { .. }), "{error:?}");
}

#[test]
fn trust_is_rechecked_before_each_operation_and_fails_once_head_has_moved() {
    use crate::commands::ReleaseProviderSet;
    let (dir, _) = fixture();
    let (_, validated) = validated_on_main(dir.path());
    validated
        .recheck_trust()
        .expect("an untouched repository is still trusted");

    std::fs::write(dir.path().join("NOTES.md"), "moved\n").unwrap();
    git(dir.path(), &["add", "NOTES.md"]);
    git(dir.path(), &["commit", "-q", "-m", "moved"]);
    let error = validated.recheck_trust().unwrap_err();
    assert!(matches!(error, GraphError::ReleaseIntentStale { .. }), "{error:?}");
}

#[test]
fn trust_is_rechecked_against_the_remote_the_intent_was_bound_to() {
    use crate::commands::ReleaseProviderSet;
    let (dir, _) = fixture();
    let (_, validated) = validated_on_main(dir.path());

    git(
        dir.path(),
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://github.com/someone-else/elsewhere.git",
        ],
    );
    let error = validated.recheck_trust().unwrap_err();
    assert!(
        matches!(error, GraphError::ReleaseIntentStale { .. }),
        "a release must not push to a different remote than it was planned for: {error:?}"
    );
}

#[test]
fn preview_and_trusted_derive_the_same_intent() {
    let (dir, _) = fixture();
    let preview = plan(dir.path(), &[], LocalReleaseSource::Preview).unwrap();
    let trusted = plan(dir.path(), &[], LocalReleaseSource::Trusted).unwrap();
    assert_eq!(preview, trusted);
}

#[test]
fn dirty_worktree_blocks_a_trusted_run_but_not_a_preview() {
    for dirt in ["tracked", "untracked"] {
        let (dir, _) = fixture();
        match dirt {
            "tracked" => std::fs::write(
                dir.path().join("Cargo.toml"),
                "[package]\nname = \"release-fixture\"\nversion = \"1.2.3\"\nedition = \"2021\"\ndescription = \"t\"\nlicense = \"MIT\"\n# edit\n",
            )
            .unwrap(),
            _ => std::fs::write(dir.path().join("scratch.txt"), "x").unwrap(),
        }
        let error = plan(dir.path(), &[], LocalReleaseSource::Trusted).unwrap_err();
        assert!(error.to_string().contains("clean worktree"), "{dirt}: {error}");
        assert!(plan(dir.path(), &[], LocalReleaseSource::Preview).unwrap().is_some());
    }
}

#[test]
fn ignored_files_do_not_block_a_trusted_run() {
    let (dir, _) = fixture();
    std::fs::write(dir.path().join(".gitignore"), "target/\n").unwrap();
    git(dir.path(), &["add", ".gitignore"]);
    git(dir.path(), &["commit", "-q", "-m", "ignore"]);
    std::fs::create_dir(dir.path().join("target")).unwrap();
    std::fs::write(dir.path().join("target/out"), "x").unwrap();
    assert!(plan(dir.path(), &[], LocalReleaseSource::Trusted).unwrap().is_some());
}

#[test]
fn package_selection_must_name_an_unreleased_package() {
    let (dir, _) = fixture();
    let selected = plan(dir.path(), &[fixture_id()], LocalReleaseSource::Preview)
        .unwrap()
        .unwrap();
    assert_eq!(selected.decision().entries()[0].package, fixture_id());

    let unknown = ReleasePackageId::new(Ecosystem::Cargo, "nope").unwrap();
    assert!(matches!(
        plan(dir.path(), &[unknown], LocalReleaseSource::Preview).unwrap_err(),
        GraphError::UnknownPackage { .. }
    ));

    git(dir.path(), &["-c", "tag.gpgSign=false", "tag", "release-fixture@1.2.3"]);
    git(
        dir.path(),
        &[
            "-c",
            "commit.gpgSign=false",
            "commit",
            "--allow-empty",
            "-qm",
            "later work",
        ],
    );
    assert!(matches!(
        plan(dir.path(), &[fixture_id()], LocalReleaseSource::Preview).unwrap_err(),
        GraphError::ReleaseSelectionInvalid {
            reason: ReleaseSelectionInvalidReason::NotARelease,
            ..
        }
    ));
}

fn grouped_repo(kind: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\", \"c\"]\n",
    )
    .unwrap();
    for name in ["a", "b", "c"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(
            root.join(name).join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\ndescription = \"t\"\nlicense = \"MIT\"\n"),
        )
        .unwrap();
    }
    std::fs::write(
        root.join("callisto.toml"),
        format!("[[{kind}-group]]\nname = \"g\"\nmembers = [\"cargo/a\", \"cargo/b\"]\n\n[[package]]\nmatch = \"cargo/*\"\npublish-to = [\"crates-io\"]\n"),
    )
    .unwrap();
    callisto_fixtures::git::init_repo(root);
    for args in [
        ["remote", "add", "origin", "https://github.com/example/grouped.git"].as_slice(),
        ["add", "."].as_slice(),
        ["commit", "-q", "-m", "fixture"].as_slice(),
    ] {
        git(root, args);
    }
    dir
}

/// `--package` keeps every fixed- or linked-group member, as the CI route does.
#[test]
fn package_selection_expands_fixed_and_linked_groups() {
    for kind in ["fixed", "linked"] {
        let dir = grouped_repo(kind);
        let id = |name| ReleasePackageId::new(Ecosystem::Cargo, name).unwrap();
        let intent = plan(dir.path(), &[id("a")], LocalReleaseSource::Preview)
            .unwrap()
            .unwrap();
        let packages: Vec<_> = intent
            .decision()
            .entries()
            .iter()
            .map(|entry| entry.package.clone())
            .collect();
        assert_eq!(packages, [id("a"), id("b")], "{kind}");
    }
}

fn route(root: &Path) -> Option<CiReleaseRoute> {
    let locator = crate::IgnoreWalkLocator::new(root);
    let workspace = Workspace::load(root.to_path_buf(), &locator, &RealGitRunner).unwrap();
    ci_release_route(&workspace).unwrap()
}

#[test]
fn artifact_slots_and_platform_packages_require_the_ci_route() {
    let (dir, _) = fixture();
    assert_eq!(route(dir.path()), None);

    let config = std::fs::read_to_string(dir.path().join("callisto.toml")).unwrap();
    std::fs::write(
        dir.path().join("callisto.toml"),
        format!("{config}[release]\nproduct-package = \"cargo/release-fixture\"\n\n[[release.artifact]]\npackage = \"cargo/release-fixture\"\ntarget = \"x86_64-unknown-linux-gnu\"\nasset-name = \"fixture.tar.gz\"\n"),
    )
    .unwrap();
    assert_eq!(route(dir.path()), Some(CiReleaseRoute::ArtifactSlots));

    let napi = tempfile::tempdir().unwrap();
    std::fs::write(
        napi.path().join("package.json"),
        r#"{"name":"addon","version":"1.0.0","napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();
    callisto_fixtures::git::init_repo(napi.path());
    assert!(matches!(
        route(napi.path()),
        Some(CiReleaseRoute::PlatformPackage { .. })
    ));
}
