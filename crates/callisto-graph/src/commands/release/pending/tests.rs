use super::*;
use crate::commands::release::provider::loopback::fixtures;
use crate::commands::release::tests::{fixture, RealGitRunner};
use crate::IgnoreWalkLocator;
use callisto_model::{
    Ecosystem, ReleaseDecisionEntry, ReleaseInclusionReason, ReleasePackageId, Version, VersionGrammar,
};

const DECISION: &str = ".callisto/release-decision.json";

fn git(root: &Path, args: &[&str]) -> String {
    let output = callisto_fixtures::git::git_command()
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Commits a decision releasing `version` and returns that commit.
fn release_commit(root: &Path, version: &str) -> CommitSha {
    let decision = ReleaseDecisionV1::new(vec![ReleaseDecisionEntry {
        package: ReleasePackageId::new(Ecosystem::Cargo, "release-fixture").unwrap(),
        target_version: Version::parse(version, VersionGrammar::SemVer).unwrap(),
        reasons: vec![ReleaseInclusionReason::ExplicitSelection],
    }])
    .unwrap();
    std::fs::create_dir_all(root.join(".callisto")).unwrap();
    std::fs::write(root.join(DECISION), serde_json::to_string_pretty(&decision).unwrap()).unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", &format!("release {version}")]);
    CommitSha::parse(&git(root, &["rev-parse", "HEAD"])).unwrap()
}

fn tag(root: &Path, version: &str) {
    git(
        root,
        &["tag", "-a", "-m", "release", &format!("release-fixture@{version}")],
    );
}

fn pending(root: &Path, limit: usize, from: Option<&CommitSha>) -> Result<Vec<PendingReleaseCommit>, GraphError> {
    let workspace = Workspace::load(root.to_path_buf(), &IgnoreWalkLocator::new(root), &RealGitRunner)?;
    pending_releases(&workspace, Path::new(DECISION), limit, from)
}

fn sources(found: &[PendingReleaseCommit]) -> Vec<&CommitSha> {
    found.iter().map(|release| &release.source).collect()
}

#[test]
fn a_release_whose_tags_all_exist_is_finished() {
    let (dir, _) = fixture();
    release_commit(dir.path(), "1.0.0");
    tag(dir.path(), "1.0.0");
    assert!(pending(dir.path(), 10, None).unwrap().is_empty());
}

#[test]
fn a_release_commit_with_no_tag_is_pending_and_names_what_is_missing() {
    let (dir, _) = fixture();
    let commit = release_commit(dir.path(), "1.0.0");
    let found = pending(dir.path(), 10, None).unwrap();
    assert_eq!(sources(&found), [&commit]);
    assert_eq!(found[0].missing, ["tag release-fixture@1.0.0"]);
    assert_eq!(found[0].packages.len(), 1);
}

#[test]
fn pending_releases_come_oldest_first_and_stop_at_the_newest_finished_one() {
    let (dir, _) = fixture();
    let root = dir.path();
    release_commit(root, "1.0.0");
    tag(root, "1.0.0");
    let second = release_commit(root, "1.1.0");
    let third = release_commit(root, "1.2.0");
    assert_eq!(sources(&pending(root, 10, None).unwrap()), [&second, &third]);

    // Releases are sequential: an unfinished one older than a finished one was released before it.
    tag(root, "1.2.0");
    assert!(pending(root, 10, None).unwrap().is_empty());
}

#[test]
fn reverting_the_decision_withdraws_every_older_release() {
    let (dir, _) = fixture();
    let root = dir.path();
    release_commit(root, "1.0.0");
    git(root, &["rm", "-q", DECISION]);
    git(root, &["commit", "-q", "-m", "revert release 1.0.0"]);
    assert!(pending(root, 10, None).unwrap().is_empty());

    let newest = release_commit(root, "1.0.0");
    assert_eq!(sources(&pending(root, 10, None).unwrap()), [&newest]);
}

#[test]
fn from_starts_at_a_release_commit_and_an_unknown_one_is_an_error() {
    let (dir, _) = fixture();
    let root = dir.path();
    release_commit(root, "1.0.0");
    let second = release_commit(root, "1.1.0");
    let third = release_commit(root, "1.2.0");
    assert_eq!(sources(&pending(root, 10, Some(&second)).unwrap()), [&second, &third]);
    assert_eq!(sources(&pending(root, 10, Some(&third)).unwrap()), [&third]);

    let elsewhere = CommitSha::parse(&"a".repeat(40)).unwrap();
    let error = pending(root, 10, Some(&elsewhere)).unwrap_err();
    assert!(error.to_string().contains("not a release commit"), "{error}");
}

#[test]
fn only_the_last_limit_release_commits_are_considered() {
    let (dir, _) = fixture();
    let root = dir.path();
    release_commit(root, "1.0.0");
    release_commit(root, "1.1.0");
    let newest = release_commit(root, "1.2.0");
    assert_eq!(sources(&pending(root, 1, None).unwrap()), [&newest]);
}

/// Commits a decision releasing `version` as an older build wrote it: another schema, no consumed changesets.
fn older_build_release_commit(root: &Path, version: &str) -> CommitSha {
    release_commit(root, version);
    let path = root.join(DECISION);
    let mut decision: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    decision["schemaVersion"] = serde_json::json!(2);
    decision.as_object_mut().unwrap().remove("consumedChangesets");
    std::fs::write(&path, serde_json::to_string_pretty(&decision).unwrap()).unwrap();
    git(root, &["commit", "-q", "-a", "--amend", "--no-edit"]);
    CommitSha::parse(&git(root, &["rev-parse", "HEAD"])).unwrap()
}

#[test]
fn a_finished_release_an_older_build_made_ends_the_scan() {
    let (dir, _) = fixture();
    let root = dir.path();
    older_build_release_commit(root, "1.0.0");
    tag(root, "1.0.0");
    let newest = release_commit(root, "1.1.0");
    assert_eq!(sources(&pending(root, 10, None).unwrap()), [&newest]);
}

#[test]
fn an_unfinished_release_an_older_build_made_is_refused() {
    let (dir, _) = fixture();
    let root = dir.path();
    older_build_release_commit(root, "1.0.0");
    let error = pending(root, 10, None).unwrap_err();
    assert!(
        matches!(error, GraphError::ReleaseDecisionDecode { ref message, .. } if message.contains("schema version 2")),
        "{error:?}"
    );
}

#[test]
fn a_repository_with_no_release_commits_has_nothing_pending() {
    let (dir, _) = fixture();
    assert!(pending(dir.path(), 10, None).unwrap().is_empty());
}

/// Answers the release lookup with captured `gh api` output: `graphql` for the release id, `rest` for the release.
struct Forge {
    graphql: &'static str,
    rest: Option<String>,
}

impl callisto_model::CommandRunner for Forge {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        if program != "gh" {
            return RealGitRunner.run(program, args, cwd);
        }
        let (stdout, exit_code) = if args.contains(&"graphql") {
            (self.graphql.to_owned(), i32::from(self.graphql.contains("\"errors\"")))
        } else {
            match &self.rest {
                Some(release) => (release.clone(), 0),
                None => (fixtures::GITHUB_RELEASE_404.to_owned(), 1),
            }
        };
        Ok(callisto_model::CommandOutput {
            exit_code: Some(exit_code),
            stdout,
            stderr: String::new(),
        })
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

fn release(draft: bool) -> Option<String> {
    let body = fixtures::github_release("release-fixture@1.0.0", draft, false, "main", &[]).to_string();
    Some(fixtures::gh_api_stdout(&body))
}

/// What a tagged release to GitHub, with no `[release]` table, is missing, as `forge` answers.
fn github_release_gaps(forge: &Forge) -> Vec<String> {
    let (dir, _) = fixture();
    std::fs::write(
        dir.path().join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/release-fixture\"\npublish-to = [\"crates-io\", \"github-release\"]\n",
    )
    .unwrap();
    let commit = release_commit(dir.path(), "1.0.0");
    tag(dir.path(), "1.0.0");
    let workspace = Workspace::load(dir.path().to_path_buf(), &IgnoreWalkLocator::new(dir.path()), forge).unwrap();
    assert!(workspace.config.product_release.is_none());
    let found = pending_releases(&workspace, Path::new(DECISION), 10, None).unwrap();
    match found.as_slice() {
        [] => Vec::new(),
        [release] if release.source == commit => release.missing.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_tagged_release_whose_github_release_is_absent_draft_or_unreadable_is_pending() {
    for forge in [
        Forge {
            graphql: fixtures::GITHUB_GRAPHQL_RELEASE_ABSENT,
            rest: None,
        },
        Forge {
            graphql: fixtures::GITHUB_GRAPHQL_RELEASE_FOUND,
            rest: release(true),
        },
        Forge {
            graphql: fixtures::GITHUB_RELEASE_404,
            rest: None,
        },
    ] {
        assert_eq!(
            github_release_gaps(&forge),
            ["published GitHub release for release-fixture@1.0.0"],
            "{}",
            forge.graphql
        );
    }
}

#[test]
fn a_tagged_release_whose_github_release_is_published_is_finished() {
    let forge = Forge {
        graphql: fixtures::GITHUB_GRAPHQL_RELEASE_FOUND,
        rest: release(false),
    };
    assert!(github_release_gaps(&forge).is_empty());
}

const CRATES_ONLY: &str = "[[package]]\nmatch = \"cargo/release-fixture\"\npublish-to = [\"crates-io\"]\n";
const WITH_GITHUB: &str =
    "[[package]]\nmatch = \"cargo/release-fixture\"\npublish-to = [\"crates-io\", \"github-release\"]\n";

/// Tags a release made under `source_config`, then commits `later_config`, and lists what is pending with no GitHub
/// release published.
fn pending_after_config_change(source_config: &str, later_config: &str) -> (CommitSha, Vec<PendingReleaseCommit>) {
    let (dir, _) = fixture();
    let root = dir.path();
    std::fs::write(root.join("callisto.toml"), source_config).unwrap();
    let commit = release_commit(root, "1.0.0");
    tag(root, "1.0.0");
    std::fs::write(root.join("callisto.toml"), later_config).unwrap();
    git(root, &["commit", "-q", "-a", "-m", "configure later releases"]);
    let forge = Forge {
        graphql: fixtures::GITHUB_GRAPHQL_RELEASE_ABSENT,
        rest: None,
    };
    let workspace = Workspace::load(root.to_path_buf(), &IgnoreWalkLocator::new(root), &forge).unwrap();
    (
        commit,
        pending_releases(&workspace, Path::new(DECISION), 10, None).unwrap(),
    )
}

#[test]
fn a_github_release_target_added_later_does_not_reopen_a_finished_release() {
    let (_, found) = pending_after_config_change(CRATES_ONLY, WITH_GITHUB);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_release_whose_source_required_a_github_release_stays_pending_after_the_target_is_removed() {
    let (commit, found) = pending_after_config_change(WITH_GITHUB, CRATES_ONLY);
    assert_eq!(sources(&found), [&commit]);
    assert_eq!(found[0].missing, ["published GitHub release for release-fixture@1.0.0"]);
}

#[test]
fn a_tag_template_changed_later_does_not_reopen_a_finished_release() {
    let later = format!("{CRATES_ONLY}tag-template = \"v{{version}}\"\n");
    let (_, found) = pending_after_config_change(CRATES_ONLY, &later);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_package_published_nowhere_at_its_release_is_not_reopened_by_a_later_target() {
    let unpublished = "[[package]]\nmatch = \"cargo/release-fixture\"\npublish-to = [\"none\"]\n";
    let (dir, _) = fixture();
    let root = dir.path();
    std::fs::write(root.join("callisto.toml"), unpublished).unwrap();
    release_commit(root, "1.0.0");
    std::fs::write(root.join("callisto.toml"), CRATES_ONLY).unwrap();
    git(root, &["commit", "-q", "-a", "-m", "publish later releases"]);
    let found = pending(root, 10, None).unwrap();
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_package_its_release_commit_config_no_longer_finds_is_judged_by_the_current_config() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("package.json"),
        "{\"name\": \"tool\", \"version\": \"1.0.0\"}\n",
    )
    .unwrap();
    callisto_fixtures::git::init_repo(root);
    let decision = ReleaseDecisionV1::new(vec![ReleaseDecisionEntry {
        package: ReleasePackageId::new(Ecosystem::Npm, "tool").unwrap(),
        target_version: Version::parse("1.0.0", VersionGrammar::SemVer).unwrap(),
        reasons: vec![ReleaseInclusionReason::ExplicitSelection],
    }])
    .unwrap();
    std::fs::create_dir_all(root.join(".callisto")).unwrap();
    std::fs::write(root.join(DECISION), serde_json::to_string_pretty(&decision).unwrap()).unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "release 1.0.0"]);
    let commit = CommitSha::parse(&git(root, &["rev-parse", "HEAD"])).unwrap();
    // A private workspace root is a package only when `callisto.toml` names it.
    std::fs::write(
        root.join("package.json"),
        "{\"name\": \"tool\", \"version\": \"1.0.0\", \"private\": true, \"workspaces\": []}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"npm/tool\"\npublish-to = [\"github-release\"]\n",
    )
    .unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "keep versioning the private root"]);
    let found = pending(root, 10, None).unwrap();
    assert_eq!(sources(&found), [&commit]);
}

#[test]
fn pending_releases_batches_blob_reads_and_memoizes_shared_historical_config() {
    struct CountingRunner {
        shows: std::sync::atomic::AtomicUsize,
        batches: std::sync::atomic::AtomicUsize,
    }
    impl callisto_model::CommandRunner for CountingRunner {
        fn run(
            &self,
            program: &str,
            args: &[&str],
            cwd: &Path,
        ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
            if program == "git" && args.first() == Some(&"show") {
                self.shows.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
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
            if program == "git" && args == ["cat-file", "--batch"] {
                self.batches.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            RealGitRunner.run_with_stdin(program, args, cwd, stdin)
        }
    }

    let (dir, _) = fixture();
    let root = dir.path();
    // Three pending release commits share an older `callisto.toml`, followed by a config change on HEAD.
    let older_cfg = format!("{CRATES_ONLY}tag-template = \"rel-{{version}}\"\n");
    std::fs::write(root.join("callisto.toml"), &older_cfg).unwrap();
    let c1 = release_commit(root, "1.0.0");
    let c2 = release_commit(root, "1.1.0");
    let c3 = release_commit(root, "1.2.0");
    std::fs::write(root.join("callisto.toml"), CRATES_ONLY).unwrap();
    git(root, &["commit", "-q", "-a", "-m", "update config"]);

    let runner = CountingRunner {
        shows: std::sync::atomic::AtomicUsize::new(0),
        batches: std::sync::atomic::AtomicUsize::new(0),
    };
    let workspace = Workspace::load(root.to_path_buf(), &IgnoreWalkLocator::new(root), &runner).unwrap();
    let found = pending_releases(&workspace, Path::new(DECISION), 10, None).unwrap();
    assert_eq!(sources(&found), [&c1, &c2, &c3]);
    assert_eq!(found[0].missing, ["tag rel-1.0.0"]);
    assert_eq!(found[1].missing, ["tag rel-1.1.0"]);
    assert_eq!(found[2].missing, ["tag rel-1.2.0"]);
    assert_eq!(
        runner.shows.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "pending_releases must batch decision/config blob reads instead of spawning per-commit `git show`"
    );
    assert_eq!(
        runner.batches.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "3 commits fit in one cat-file --batch chunk"
    );
}

/// Records the arguments of every `gh` call and answers like `forge`.
struct RecordingForge {
    forge: Forge,
    gh_calls: std::sync::Mutex<Vec<String>>,
}

impl callisto_model::CommandRunner for RecordingForge {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        if program == "gh" {
            self.gh_calls
                .lock()
                .expect("no test thread panicked holding it")
                .push(args.join(" "));
        }
        self.forge.run(program, args, cwd)
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.forge.run_with_stdin(program, args, cwd, stdin)
    }
}

#[test]
fn a_changelog_repository_does_not_move_where_pending_looks_for_the_github_release() {
    let (dir, _) = fixture();
    std::fs::write(
        dir.path().join("callisto.toml"),
        format!("{WITH_GITHUB}\n[changelog]\nrepository = \"example/elsewhere\"\n"),
    )
    .unwrap();
    release_commit(dir.path(), "1.0.0");
    tag(dir.path(), "1.0.0");
    let runner = RecordingForge {
        forge: Forge {
            graphql: fixtures::GITHUB_GRAPHQL_RELEASE_FOUND,
            rest: release(false),
        },
        gh_calls: std::sync::Mutex::default(),
    };
    let workspace = Workspace::load(dir.path().to_path_buf(), &IgnoreWalkLocator::new(dir.path()), &runner).unwrap();
    let found = pending_releases(&workspace, Path::new(DECISION), 10, None).unwrap();
    assert!(found.is_empty(), "{found:?}");
    let calls = runner.gh_calls.lock().unwrap();
    assert!(
        calls
            .iter()
            .any(|call| call.contains("owner=example") && call.contains("name=release-fixture")),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|call| call.contains("elsewhere")), "{calls:?}");
}
