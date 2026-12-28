#![cfg(unix)]

//! Black-box durable-release acceptance tests.
//!
//! These tests intentionally drive the compiled `callisto` binary over a
//! real Git repository. Registry and forge programs are replaced only at the
//! process boundary, allowing the test to assert the observable release
//! contract without coupling to graph-private prepared-operation types.

#[path = "common/release_harness.rs"]
mod release_harness;

use std::fs;

use release_harness::*;

mod historical_version_authority {
    use super::*;
    use std::path::Path;

    use callisto_model::{atomic::atomic_write, ApplyPermit, ReleaseDecisionV1};

    struct ManifestRoster(Vec<callisto_model::Package>);

    impl callisto_graph::DependencyResolver for ManifestRoster {
        fn packages(&self) -> impl Iterator<Item = &callisto_model::Package> {
            self.0.iter()
        }

        fn dependencies_of(&self, _: &callisto_model::PackageId) -> impl Iterator<Item = &callisto_model::DepEdge> {
            std::iter::empty()
        }

        fn dependents_of(&self, _: &callisto_model::PackageId) -> impl Iterator<Item = &callisto_model::DepEdge> {
            std::iter::empty()
        }
    }

    fn write(root: &Path, path: &str, content: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        atomic_write(&path, content, &ApplyPermit::force_for_tests()).unwrap();
    }

    fn write_workspace_version(root: &Path, version: callisto_model::Version) {
        let text = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        let updated: String = text
            .lines()
            .map(|line| {
                if line.starts_with("version = ") {
                    format!("version = \"{}\"\n", version.render())
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        write(root, "Cargo.toml", &updated);
    }

    fn inherited_release_fixture(root_authority: bool) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        callisto_fixtures::git::init_repo(root);
        git(
            root,
            &["remote", "add", "origin", "https://github.com/example/inherited.git"],
        );
        write(
            root,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n\n\
             [workspace.package]\nversion = \"0.1.0\"\n",
        );
        for name in ["a", "b"] {
            write(
                root,
                &format!("crates/{name}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\nversion.workspace = true\nedition = \"2021\"\ndescription = \"x\"\nlicense = \"MIT\"\n"),
            );
            write(root, &format!("crates/{name}/src/lib.rs"), "\n");
        }
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "initial workspace"]);
        let init = callisto(root, &["init", "--yes", "--versioning", "independent"]);
        assert!(init.status.success(), "{}", String::from_utf8_lossy(&init.stderr));
        let config = fs::read_to_string(root.join("callisto.toml")).unwrap();
        write(
            root,
            "callisto.toml",
            &format!(
                "{config}\n[[package]]\nmatch = \"cargo/a\"\npublish-to = [\"crates-io\"]\n\n\
                 [[package]]\nmatch = \"cargo/b\"\npublish-to = [\"crates-io\"]\n\n\
                 [[fixed-group]]\nname = \"shared\"\nmembers = [\"cargo/a\", \"cargo/b\"]\n",
            ),
        );
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "configure callisto"]);
        let add = callisto(
            root,
            &["add", "--package", "cargo/a:patch", "--summary", "Fix shared version"],
        );
        assert!(add.status.success(), "{}", String::from_utf8_lossy(&add.stderr));
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "add pending changeset"]);
        let version = callisto(
            root,
            &["version", "--no-refresh-lockfiles", "--emit-decision", DECISION_PATH],
        );
        assert!(version.status.success(), "{}", String::from_utf8_lossy(&version.stderr));
        if root_authority {
            write_workspace_version(root, callisto_model::Version::semver(0, 1, 1));
            for name in ["a", "b"] {
                write(
                    root,
                    &format!("crates/{name}/Cargo.toml"),
                    &format!("[package]\nname = \"{name}\"\nversion.workspace = true\nedition = \"2021\"\ndescription = \"x\"\nlicense = \"MIT\"\n"),
                );
            }
        }
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "release shared version"]);
        let commit = git(root, &["rev-parse", "HEAD"]);
        git(root, &["checkout", "--detach", &commit]);
        (dir, commit)
    }

    fn plan(root: &Path, commit: &str, decision_path: &str, out: &Path) -> std::process::Output {
        callisto(
            root,
            &[
                "release",
                "plan",
                "--from-release-commit",
                commit,
                "--decision",
                decision_path,
                "--out",
                out.to_str().unwrap(),
            ],
        )
    }

    #[test]
    fn inherited_version_emit_commit_plan_preserves_the_claimed_roster() {
        let (dir, commit) = inherited_release_fixture(false);
        let root = dir.path();
        let delta = git(
            root,
            &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD^", "HEAD"],
        );
        assert!(!delta.lines().any(|path| path == "Cargo.toml"));
        for name in ["a", "b"] {
            assert!(delta.lines().any(|path| path == format!("crates/{name}/Cargo.toml")));
            assert!(delta.lines().any(|path| path == format!("crates/{name}/CHANGELOG.md")));
        }
        let decision_bytes = fs::read(root.join(DECISION_PATH)).unwrap();
        let decision: ReleaseDecisionV1 = serde_json::from_slice(&decision_bytes).unwrap();
        assert_eq!(decision.entries().len(), 2);
        assert!(decision
            .entries()
            .iter()
            .all(|entry| entry.target_version.render() == "0.1.1"));
        let external = tempfile::tempdir().unwrap();
        let intent_path = external.path().join("intent.json");
        let out = plan(root, &commit, "./.callisto/release-decision.json", &intent_path);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let intent: callisto_model::ReleaseIntentV1 = serde_json::from_slice(&fs::read(intent_path).unwrap()).unwrap();
        assert_eq!(*intent.decision(), decision);
        assert_eq!(fs::read(root.join(DECISION_PATH)).unwrap(), decision_bytes);
    }

    #[test]
    fn inherited_root_authority_change_is_accepted_with_unchanged_member_manifests() {
        let (dir, commit) = inherited_release_fixture(true);
        let root = dir.path();
        let delta = git(
            root,
            &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD^", "HEAD"],
        );
        assert!(delta.lines().any(|path| path == "Cargo.toml"));
        for name in ["a", "b"] {
            assert!(!delta.lines().any(|path| path == format!("crates/{name}/Cargo.toml")));
        }
        let external = tempfile::tempdir().unwrap();
        let intent_path = external.path().join("intent.json");
        let out = plan(root, &commit, DECISION_PATH, &intent_path);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let decision: ReleaseDecisionV1 = serde_json::from_slice(&fs::read(root.join(DECISION_PATH)).unwrap()).unwrap();
        let intent: callisto_model::ReleaseIntentV1 = serde_json::from_slice(&fs::read(intent_path).unwrap()).unwrap();
        assert_eq!(*intent.decision(), decision);
    }

    #[test]
    fn inherited_release_plan_rejects_an_unclaimed_shared_version_owner() {
        let (dir, _) = inherited_release_fixture(true);
        let root = dir.path();
        let decision: ReleaseDecisionV1 = serde_json::from_slice(&fs::read(root.join(DECISION_PATH)).unwrap()).unwrap();
        let reduced = ReleaseDecisionV1::new(
            decision
                .entries()
                .iter()
                .filter(|entry| entry.package.name() == "a")
                .cloned()
                .collect(),
        )
        .unwrap()
        .consuming(decision.consumed_changesets().to_vec());
        write(root, DECISION_PATH, &serde_json::to_string_pretty(&reduced).unwrap());
        git(root, &["add", DECISION_PATH]);
        git(root, &["commit", "--amend", "--no-edit"]);
        let commit = git(root, &["rev-parse", "HEAD"]);
        let external = tempfile::tempdir().unwrap();
        let intent = external.path().join("intent.json");
        let out = plan(root, &commit, DECISION_PATH, &intent);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(error.contains("E165") && error.contains("unclaimed"), "{error}");
        assert!(!intent.exists());
    }

    #[test]
    fn inherited_release_plan_rejects_a_root_version_that_disagrees_with_the_decision() {
        let (dir, _) = inherited_release_fixture(true);
        let root = dir.path();
        write_workspace_version(root, callisto_model::Version::semver(0, 9, 0));
        git(root, &["add", "Cargo.toml"]);
        git(root, &["commit", "--amend", "--no-edit"]);
        let commit = git(root, &["rev-parse", "HEAD"]);
        let external = tempfile::tempdir().unwrap();
        let intent = external.path().join("intent.json");
        let out = plan(root, &commit, DECISION_PATH, &intent);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(error.contains("E165") && error.contains("manifest version"), "{error}");
        assert!(!intent.exists());
    }

    #[test]
    fn release_commit_plan_rejects_escaping_and_control_character_paths() {
        let (dir, commit) = inherited_release_fixture(false);
        let external = tempfile::tempdir().unwrap();
        for path in [
            "../release-decision.json",
            ".callisto/../../release-decision.json",
            "bad\npath",
            "bad\rpath",
        ] {
            let intent = external.path().join("intent.json");
            let out = plan(dir.path(), &commit, path, &intent);
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "accepted malicious decision path {path:?}");
            assert!(
                error.contains("E164") || error.contains("E226"),
                "unexpected path diagnostic: {error}",
            );
            assert!(!intent.exists());
        }
    }

    #[test]
    fn release_commit_verification_normalizes_member_paths_and_rejects_unsafe_roster_paths() {
        use callisto_graph::DependencyResolver;

        let (dir, raw_commit) = inherited_release_fixture(false);
        let root = dir.path();
        let commit = callisto_model::CommitSha::parse(&raw_commit).unwrap();
        for unsafe_path in [
            None,
            Some("../Cargo.toml"),
            Some("/Cargo.toml"),
            Some("bad\nCargo.toml"),
        ] {
            let runner = callisto_fixtures::git::GitRunner;
            let locator = callisto_graph::locate::IgnoreWalkLocator::new(root);
            let loaded = callisto_graph::Workspace::load(root.to_path_buf(), &locator, &runner).unwrap();
            let mut packages: Vec<_> = loaded.graph.packages().cloned().collect();
            for package in &mut packages {
                for manifest in &mut package.manifests {
                    manifest.path = format!("./{}", manifest.path.display()).into();
                }
                if let Some(changelog) = &mut package.changelog {
                    *changelog = format!("./{}", changelog.display()).into();
                }
            }
            if let Some(path) = unsafe_path {
                packages[0].manifests[0].path = path.into();
            }
            let workspace = callisto_graph::Workspace {
                root: loaded.root,
                config: loaded.config,
                graph: ManifestRoster(packages),
                tags: loaded.tags,
                git: loaded.git,
                origin_cache: loaded.origin_cache,
                runner: loaded.runner,
                manifest_cache: loaded.manifest_cache,
                identity: loaded.identity,
            };
            let result = callisto_graph::commands::derive_release_commit_decision(
                &workspace,
                &commit,
                Path::new("./.callisto/release-decision.json"),
            );
            match unsafe_path {
                None => {
                    let expected: ReleaseDecisionV1 =
                        serde_json::from_slice(&fs::read(root.join(DECISION_PATH)).unwrap()).unwrap();
                    assert_eq!(result.unwrap(), expected);
                }
                Some("../Cargo.toml") => assert!(matches!(
                    result,
                    Err(callisto_graph::GraphError::Model(
                        callisto_model::ModelError::PathTraversal { .. }
                    )),
                )),
                Some("/Cargo.toml") => assert!(matches!(
                    result,
                    Err(callisto_graph::GraphError::Model(
                        callisto_model::ModelError::AbsolutePath { .. }
                    )),
                )),
                Some(_) => assert!(matches!(result, Err(callisto_graph::GraphError::ReleaseCommand { .. }))),
            }
        }
    }
}

/// The original bug this whole redesign exists to fix: a fixed-group cascade
/// bumps a sibling package with no changeset naming it directly. The prior
/// re-derivation approach only trusted a direct changeset-to-package match
/// and rejected exactly this commit shape in production.
#[test]
fn fixed_group_cascade_bump_without_direct_changeset_is_accepted() {
    let (dir, release_commit) = fixed_group_release_commit_fixture();
    let root = dir.path();
    let external = tempfile::tempdir().unwrap();
    let intent = external.path().join("release-intent.json");

    let plan = callisto(
        root,
        &[
            "release",
            "plan",
            "--from-release-commit",
            &release_commit,
            "--decision",
            DECISION_PATH,
            "--out",
            intent.to_str().unwrap(),
        ],
    );
    assert!(
        plan.status.success(),
        "release plan must accept a fixed-group cascade bump with no direct changeset: {}",
        String::from_utf8_lossy(&plan.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&intent).unwrap()).unwrap();
    let packages = value["decision"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["package"].as_str().unwrap().to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        packages,
        std::collections::BTreeSet::from(["cargo/crate-a".to_owned(), "cargo/crate-b".to_owned()]),
        "both fixed-group members must be authorized, not just the one with a direct changeset"
    );
}
#[test]
fn execute_rejects_an_intent_whose_artifact_repository_is_not_the_configured_one() {
    let (dir, release_commit) = product_release_commit_fixture();
    let root = dir.path();
    let external = tempfile::tempdir().unwrap();
    let intent = plan_product_intent(root, external.path(), &release_commit);
    let artifacts = create_product_artifacts(external.path());
    let manifest = external.path().join("artifact-manifest.json");
    let create_manifest = callisto(
        root,
        &[
            "release",
            "artifact-manifest",
            "--intent",
            intent.to_str().unwrap(),
            "--artifact-dir",
            artifacts.to_str().unwrap(),
            "--out",
            manifest.to_str().unwrap(),
        ],
    );
    assert!(create_manifest.status.success());
    let config = root.join("callisto.toml");
    let moved = fs::read_to_string(&config).unwrap().replace(
        "forge-repository = \"example/core-crate\"",
        "forge-repository = \"example/moved\"",
    );
    fs::write(&config, moved).unwrap();
    let receipt = external.path().join("release-receipt.json");
    let (bin, log, forge_marker, git_trace) = fake_publishers(external.path(), &release_commit, false);
    let out = execute_product(
        root,
        &intent,
        &manifest,
        &artifacts,
        &receipt,
        FakePublishers {
            bin: &bin,
            log: &log,
            forge_marker: &forge_marker,
            git_trace: &git_trace,
        },
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(
        err.contains("E230")
            && err.contains("`example/moved`")
            && err.contains("`example/core-crate`")
            && !err.contains("profile"),
        "{err}"
    );
    assert!(!log.exists() || !fs::read_to_string(&log).unwrap().contains("cargo publish"));
    assert!(!receipt.exists());
}

#[test]
fn merged_release_commit_executes_exactly_once_through_real_cli() {
    let (dir, release_commit) = release_commit_fixture();
    let external = tempfile::tempdir().unwrap();
    let root = dir.path();
    let intent = plan_intent(root, external.path(), &release_commit);
    let receipt = external.path().join("release-receipt.json");
    let (bin, log, forge_marker, git_trace) = fake_publishers(external.path(), &release_commit, false);

    let publishers = FakePublishers {
        bin: &bin,
        log: &log,
        forge_marker: &forge_marker,
        git_trace: &git_trace,
    };

    let first = execute(root, &intent, &receipt, publishers);
    assert!(
        first.status.success(),
        "release execute failed: {}\nGit command trace:\n{}\nEffect trace:\n{}",
        String::from_utf8_lossy(&first.stderr),
        fs::read_to_string(&git_trace).unwrap_or_else(|_| "<unavailable>".to_owned()),
        fs::read_to_string(&log).unwrap_or_else(|_| "<unavailable>".to_owned())
    );
    assert!(git(root, &["tag", "--list", "core-crate@0.2.0"]).contains("core-crate@0.2.0"));
    let effects = fs::read_to_string(&log).unwrap();
    assert!(effects.contains("cargo publish"));
    assert_argv_within_allowlists(&log, &git_trace);
    assert!(effects.contains("git push"));
    assert!(effects.contains("gh release create"));
    assert!(receipt.exists(), "a successful release must persist a terminal receipt");

    let second = execute(root, &intent, &receipt, publishers);
    assert!(
        second.status.success(),
        "a completed release must be adopted without retrying effects: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let after_second_execute = fs::read_to_string(&log).unwrap();
    for effect in ["cargo publish", "git push", "gh release create"] {
        assert_eq!(
            after_second_execute.matches(effect).count(),
            effects.matches(effect).count(),
            "a second execute must not repeat `{effect}`"
        );
    }
}

#[test]
fn product_artifacts_are_uploaded_once_and_recovered_from_provider_observation() {
    let (dir, release_commit) = product_release_commit_fixture();
    let external = tempfile::tempdir().unwrap();
    let root = dir.path();
    let intent = plan_product_intent(root, external.path(), &release_commit);
    let artifacts = create_product_artifacts(external.path());
    let manifest = external.path().join("artifact-manifest.json");
    let create_manifest = callisto(
        root,
        &[
            "release",
            "artifact-manifest",
            "--intent",
            intent.to_str().unwrap(),
            "--artifact-dir",
            artifacts.to_str().unwrap(),
            "--out",
            manifest.to_str().unwrap(),
        ],
    );
    assert!(
        create_manifest.status.success(),
        "artifact manifest creation failed: {}",
        String::from_utf8_lossy(&create_manifest.stderr)
    );
    let receipt = external.path().join("release-receipt.json");
    let (bin, log, forge_marker, git_trace) = fake_publishers(external.path(), &release_commit, false);
    let publishers = FakePublishers {
        bin: &bin,
        log: &log,
        forge_marker: &forge_marker,
        git_trace: &git_trace,
    };

    let first = execute_product(root, &intent, &manifest, &artifacts, &receipt, publishers);
    assert!(
        first.status.success(),
        "product release execution failed: {}\n{}",
        String::from_utf8_lossy(&first.stderr),
        fs::read_to_string(&log).unwrap_or_else(|_| "<no effect trace>".to_owned()),
    );
    let effects = fs::read_to_string(&log).unwrap();
    for asset in PRODUCT_ASSETS {
        assert!(
            effects.contains("gh release upload callisto@0.2.0") && effects.contains(asset),
            "each planned product artifact must be uploaded: missing {asset} in {effects}"
        );
    }
    assert_eq!(effects.matches("gh release upload").count(), PRODUCT_ASSETS.len());
    assert!(!effects.contains(".hidden-metadata"));
    assert!(!effects.contains("nested/unlisted-artifact"));

    fs::remove_file(&receipt).unwrap();
    let recovered = execute_product(root, &intent, &manifest, &artifacts, &receipt, publishers);
    assert!(
        recovered.status.success(),
        "product rerun failed: {}\n{}",
        String::from_utf8_lossy(&recovered.stderr),
        fs::read_to_string(&log).unwrap_or_else(|_| "<no effect trace>".to_owned()),
    );
    let after_rerun = fs::read_to_string(&log).unwrap();
    assert_eq!(
        after_rerun.matches("gh release upload").count(),
        PRODUCT_ASSETS.len(),
        "a rerun must never upload an existing product artifact again"
    );
    assert!(receipt.exists());
    assert_argv_within_allowlists(&log, &git_trace);
}

#[test]
fn failed_publish_fails_the_run_and_never_tags() {
    let (dir, release_commit) = release_commit_fixture();
    let external = tempfile::tempdir().unwrap();
    let root = dir.path();
    let intent = plan_intent(root, external.path(), &release_commit);
    let receipt = external.path().join("release-receipt.json");
    let (bin, log, forge_marker, git_trace) = fake_publishers(external.path(), &release_commit, true);

    let publishers = FakePublishers {
        bin: &bin,
        log: &log,
        forge_marker: &forge_marker,
        git_trace: &git_trace,
    };

    let output = execute(root, &intent, &receipt, publishers);
    assert!(
        !output.status.success(),
        "a failed registry publish must fail release execution"
    );
    assert!(fs::read_to_string(&log).unwrap().contains("cargo publish"));
    assert!(git(root, &["tag", "--list", "core-crate@0.2.0"]).is_empty());
    assert!(!receipt.exists());
}

#[test]
fn newer_coordinator_executes_and_reruns_an_older_release_source() {
    let (source_dir, release_commit) = release_commit_fixture();
    let source = source_dir.path();
    let (coordinator_dir, coordinator_revision) = coordinator_checkout(source, &release_commit);
    let coordinator = coordinator_dir.path();
    let external = tempfile::tempdir().unwrap();
    let intent = plan_intent_from_source(coordinator, source, external.path(), &release_commit);
    let receipt = external.path().join("release-receipt.json");
    let (bin, log, forge_marker, git_trace) = fake_publishers(external.path(), &release_commit, false);
    let publishers = FakePublishers {
        bin: &bin,
        log: &log,
        forge_marker: &forge_marker,
        git_trace: &git_trace,
    };

    let first = execute_from_coordinator(coordinator, source, &intent, &receipt, publishers);
    assert!(
        first.status.success(),
        "new coordinator execution failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let issued: serde_json::Value =
        serde_json::from_slice(&fs::read(&receipt).expect("initial receipt must exist")).unwrap();
    assert_eq!(issued["envelope"]["orchestrationRevision"], coordinator_revision);
    assert_eq!(issued["envelope"]["releaseSourceRevision"], release_commit);

    fs::remove_file(&receipt).unwrap();
    let effects = fs::read_to_string(&log).unwrap();
    let recovered = execute_from_coordinator(coordinator, source, &intent, &receipt, publishers);
    assert!(
        recovered.status.success(),
        "new coordinator rerun failed: {}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    let after_rerun = fs::read_to_string(&log).unwrap();
    for effect in ["cargo publish", "git push", "gh release create"] {
        assert_eq!(
            after_rerun.matches(effect).count(),
            effects.matches(effect).count(),
            "a rerun must observe the old source's remote effects instead of repeating `{effect}`"
        );
    }
}

#[test]
fn changed_checkout_after_planning_never_reaches_a_publish_boundary() {
    let (dir, release_commit) = release_commit_fixture();
    let external = tempfile::tempdir().unwrap();
    let root = dir.path();
    let intent = plan_intent(root, external.path(), &release_commit);
    let receipt = external.path().join("release-receipt.json");
    let (bin, log, forge_marker, git_trace) = fake_publishers(external.path(), &release_commit, false);

    // This simulates a checkout which changed after plan approval but before
    // the gated execution job.  It must fail before any publisher or forge
    // process is invoked; a stale intent is never a partial authorization.
    fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core-crate\"\nversion = \"0.2.1\"\nedition = \"2021\"\n",
    )
    .unwrap();

    let publishers = FakePublishers {
        bin: &bin,
        log: &log,
        forge_marker: &forge_marker,
        git_trace: &git_trace,
    };
    let output = execute(root, &intent, &receipt, publishers);
    assert!(
        !output.status.success(),
        "a changed checkout must invalidate the approved release intent"
    );
    assert!(
        !log.exists(),
        "intent validation must fail before any external release side effect"
    );
    assert!(git(root, &["tag", "--list", "core-crate@0.2.0"]).is_empty());
    assert!(!receipt.exists());
}

/// Committing (unlike the dirty-worktree case above) reaches the fresh-derivation check, so this expects E124.
#[test]
fn committed_change_after_planning_is_rejected_as_a_stale_intent() {
    let (dir, release_commit) = release_commit_fixture();
    let external = tempfile::tempdir().unwrap();
    let root = dir.path();
    let intent = plan_intent(root, external.path(), &release_commit);
    let receipt = external.path().join("release-receipt.json");
    let (bin, log, forge_marker, git_trace) = fake_publishers(external.path(), &release_commit, false);

    // The tree is clean here, so this must fail via the fresh-derivation mismatch, not the dirty-tree check.
    fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core-crate\"\nversion = \"0.2.1\"\nedition = \"2021\"\n",
    )
    .unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "further change after approval"]);
    assert!(
        git(root, &["status", "--porcelain"]).is_empty(),
        "the checkout must be clean, not merely re-committed"
    );

    let publishers = FakePublishers {
        bin: &bin,
        log: &log,
        forge_marker: &forge_marker,
        git_trace: &git_trace,
    };
    let output = execute(root, &intent, &receipt, publishers);
    assert!(
        !output.status.success(),
        "a committed change after planning must invalidate the approved release intent"
    );
    assert!(
        diagnostic_codes(&output).iter().any(|code| code == "E124"),
        "a fresh-derivation mismatch must surface E124: {}",
        stderr_of(&output)
    );
    assert!(
        !log.exists(),
        "intent validation must fail before any external release side effect"
    );
    assert!(!receipt.exists());
}

/// A decision file that deserializes cleanly (its digest matches its own
/// entries) but whose claimed target version doesn't match what the commit
/// actually changed the manifest to. This is the diff-vs-decision cross-check,
/// distinct from digest tampering: nothing here is individually corrupt, the
/// two just disagree.
#[test]
fn release_plan_rejects_a_commit_whose_manifest_disagrees_with_its_own_decision() {
    let (dir, _release_commit) = release_commit_fixture();
    let root = dir.path();

    fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core-crate\"\nversion = \"9.9.9\"\nedition = \"2021\"\n",
    )
    .unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "--amend", "--no-edit"]);
    let release_commit = git(root, &["rev-parse", "HEAD"]);
    git(root, &["checkout", "--detach", &release_commit]);

    let external = tempfile::tempdir().unwrap();
    let out = external.path().join("must-not-exist.json");
    let result = callisto(
        root,
        &[
            "release",
            "plan",
            "--from-release-commit",
            &release_commit,
            "--decision",
            DECISION_PATH,
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        !result.status.success(),
        "a manifest that disagrees with the committed decision's claimed version must be rejected"
    );
    assert!(!out.exists());
}

/// A decision file whose entries were hand-edited after the fact fails its
/// own content digest check. `ReleaseDecisionV1`'s custom `Deserialize`
/// rejects this before the diff cross-check ever runs -- the digest is the
/// tamper-evidence primitive the whole persist-and-verify design rests on.
#[test]
fn release_plan_rejects_a_hand_tampered_decision_file() {
    let (dir, _release_commit) = release_commit_fixture();
    let root = dir.path();

    let decision_path = root.join(DECISION_PATH);
    let tampered = fs::read_to_string(&decision_path).unwrap().replace("0.2.0", "9.9.9");
    fs::write(&decision_path, tampered).unwrap();
    git(root, &["add", "-A"]);
    git(root, &["commit", "--amend", "--no-edit"]);
    let release_commit = git(root, &["rev-parse", "HEAD"]);
    git(root, &["checkout", "--detach", &release_commit]);

    let external = tempfile::tempdir().unwrap();
    let out = external.path().join("must-not-exist.json");
    let result = callisto(
        root,
        &[
            "release",
            "plan",
            "--from-release-commit",
            &release_commit,
            "--decision",
            DECISION_PATH,
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        !result.status.success(),
        "a decision file whose entries no longer match its own digest must be rejected"
    );
    assert!(!out.exists());
}

#[test]
fn release_plan_rejects_a_commit_that_is_not_checked_out_and_writes_nothing() {
    let (dir, release_commit) = release_commit_fixture();
    let root = dir.path();
    let parent = git(root, &["rev-parse", "HEAD^"]);
    let out = root.join("must-not-exist.json");
    let result = callisto(
        root,
        &[
            "release",
            "plan",
            "--from-release-commit",
            &parent,
            "--decision",
            DECISION_PATH,
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(!result.status.success());
    assert!(
        !out.exists(),
        "a stale release commit must not produce an intent that could later be executed; current release commit was {release_commit}"
    );
}

/// No read-only mode exists: planning already writes only `--out`, so `--dry-run` is rejected outright.
#[test]
fn release_plan_dry_run_is_rejected_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let out = root.join("must-not-exist.json");
    let result = callisto(
        root,
        &[
            "--dry-run",
            "release",
            "plan",
            "--package",
            "cargo/example",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(!result.status.success(), "release plan --dry-run must be rejected");
    assert!(
        diagnostic_codes(&result).iter().any(|code| code == "E309"),
        "release plan --dry-run must surface release_plan_dry_run: {}",
        stderr_of(&result)
    );
    assert!(!out.exists());
}

/// No read-only mode exists: execution either performs remote effects under authorization or does not run.
#[test]
fn release_execute_dry_run_is_rejected_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let receipt = root.join("must-not-exist-receipt.json");
    let result = callisto(
        root,
        &[
            "--dry-run",
            "release",
            "execute",
            "--intent",
            "does-not-exist-intent.json",
            "--receipt",
            receipt.to_str().unwrap(),
            "--orchestration-revision",
            "0000000000000000000000000000000000000000",
        ],
    );
    assert!(!result.status.success(), "release execute --dry-run must be rejected");
    assert!(
        diagnostic_codes(&result).iter().any(|code| code == "E309"),
        "release execute --dry-run must surface release_execute_dry_run: {}",
        stderr_of(&result)
    );
    assert!(!receipt.exists());
}

/// No read-only mode exists: the manifest records what was actually built, never a hypothetical preview.
#[test]
fn release_artifact_manifest_dry_run_is_rejected_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let out = root.join("must-not-exist-manifest.json");
    let result = callisto(
        root,
        &[
            "--dry-run",
            "release",
            "artifact-manifest",
            "--intent",
            "does-not-exist-intent.json",
            "--artifact-dir",
            "does-not-exist-dir",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        !result.status.success(),
        "release artifact-manifest --dry-run must be rejected"
    );
    assert!(
        diagnostic_codes(&result).iter().any(|code| code == "E309"),
        "release artifact-manifest --dry-run must surface release_artifact_manifest_dry_run: {}",
        stderr_of(&result)
    );
    assert!(!out.exists());
}

mod static_python_release {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, path::Path};

    use callisto_model::{
        atomic::atomic_write, ApplyPermit, ProviderEvidenceV1, ProviderObservationV1, ReleaseDecisionV1,
        ReleaseIntentV1, ReleaseReceiptV1, VersionGrammar,
    };

    const PACKAGE: &str = "pypi/stable-python";
    const REMOTE: &str = "https://github.com/example/stable-python.git";
    const TAG: &str = "stable-python@0.2.0";

    fn write_fixture(path: &Path, content: &str) {
        atomic_write(path, content, &ApplyPermit::force_for_tests()).unwrap();
    }

    fn release_fixture() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        callisto_fixtures::git::init_repo(root);
        git(root, &["remote", "add", "origin", REMOTE]);
        write_fixture(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = []\nresolver = \"2\"\n",
        );
        write_fixture(
            &root.join("pkg/pyproject.toml"),
            "[project]\nname = \"stable-python\"\nversion = \"0.1.0\"\n",
        );
        write_fixture(&root.join(".gitignore"), "/pkg/dist/\n");
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "initial Python workspace"]);

        let init = callisto(root, &["init", "--yes", "--versioning", "independent"]);
        assert!(init.status.success(), "Python init failed: {}", stderr_of(&init));
        let config_path = root.join("callisto.toml");
        let config = fs::read_to_string(&config_path).unwrap();
        write_fixture(
            &config_path,
            &format!("{config}\n[[package]]\nmatch = \"{PACKAGE}\"\npublish-to = [\"pypi\", \"github-release\"]\n"),
        );
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "configure Python release"]);

        let add = callisto(
            root,
            &[
                "add",
                "--package",
                "pypi/stable-python:minor",
                "--summary",
                "Ship stable Python release",
            ],
        );
        assert!(add.status.success(), "Python changeset failed: {}", stderr_of(&add));
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "add Python changeset"]);
        let pending = fs::read_dir(root.join(".changeset"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension().is_some_and(|extension| extension == "md")
                    && path.file_name().is_some_and(|name| name != "README.md")
            })
            .collect::<Vec<_>>();
        assert_eq!(pending.len(), 1, "the parent must contain the actual release input");

        let applied = callisto(
            root,
            &["version", "--no-refresh-lockfiles", "--emit-decision", DECISION_PATH],
        );
        assert!(
            applied.status.success(),
            "Python version apply failed: {}",
            stderr_of(&applied)
        );
        assert_eq!(
            fs::read_to_string(root.join("pkg/pyproject.toml")).unwrap(),
            "[project]\nname = \"stable-python\"\nversion = \"0.2.0\"\n"
        );
        assert!(fs::read_to_string(root.join("pkg/CHANGELOG.md"))
            .unwrap()
            .contains("Ship stable Python release"));
        for changeset in pending {
            assert!(!changeset.exists(), "version must consume its pending changeset");
        }
        git(root, &["add", "-A"]);
        git(root, &["commit", "-m", "release stable-python 0.2.0"]);
        let revision = git(root, &["rev-parse", "HEAD"]);
        git(root, &["checkout", "--detach", &revision]);
        assert!(git(root, &["status", "--porcelain"]).is_empty());
        (dir, revision)
    }

    fn plan(root: &Path, revision: &str, out: &Path) -> std::process::Output {
        callisto(
            root,
            &[
                "release",
                "plan",
                "--from-release-commit",
                revision,
                "--decision",
                DECISION_PATH,
                "--out",
                out.to_str().unwrap(),
            ],
        )
    }

    fn assert_python_intent(path: &Path) -> ReleaseIntentV1 {
        let bytes = fs::read(path).unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(wire["decision"]["entries"][0]["package"], PACKAGE);
        assert_eq!(wire["decision"]["entries"][0]["targetVersion"], "0.2.0");
        let intent: ReleaseIntentV1 = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(intent.decision().entries().len(), 1);
        assert_eq!(
            intent.decision().entries()[0].target_version.grammar(),
            VersionGrammar::Pep440
        );
        assert_eq!(intent.operations().len(), 4);
        for operation in intent.operations() {
            let id = operation.id();
            assert_eq!(id.package.to_string(), PACKAGE);
            assert_eq!(id.version.grammar(), VersionGrammar::Pep440);
            assert_eq!(id.version.render(), "0.2.0");
            for prerequisite in operation.prerequisites() {
                assert_eq!(prerequisite.version.grammar(), VersionGrammar::Pep440);
            }
        }
        assert_eq!(serde_json::to_value(&intent).unwrap(), wire);
        intent
    }

    fn replace_committed_decision(root: &Path, decision: &serde_json::Value) -> String {
        write_fixture(
            &root.join(DECISION_PATH),
            &serde_json::to_string_pretty(decision).unwrap(),
        );
        git(root, &["add", DECISION_PATH]);
        git(root, &["commit", "--amend", "--no-edit"]);
        git(root, &["rev-parse", "HEAD"])
    }

    #[test]
    fn python_stable_emit_decision_commit_plan_preserves_native_versions() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let decision_bytes = fs::read(dir.path().join(DECISION_PATH)).unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&decision_bytes).unwrap();
        assert_eq!(wire["schemaVersion"], ReleaseDecisionV1::SCHEMA_VERSION);
        assert_eq!(wire["entries"][0]["targetVersion"], "0.2.0");
        let out = external.path().join("intent.json");
        let result = plan(dir.path(), &revision, &out);
        assert!(
            result.status.success(),
            "Python committed release plan failed: {}",
            stderr_of(&result)
        );
        let intent = assert_python_intent(&out);
        let decision: ReleaseDecisionV1 = serde_json::from_slice(&decision_bytes).unwrap();
        assert_eq!(decision.entries()[0].target_version.grammar(), VersionGrammar::Pep440);
        assert_eq!(*intent.decision(), decision);
        assert_eq!(serde_json::to_value(decision).unwrap(), wire);
        assert_eq!(fs::read(dir.path().join(DECISION_PATH)).unwrap(), decision_bytes);
    }

    #[test]
    fn python_stable_release_plan_rejects_unsupported_schema_and_tampered_digest() {
        let (dir, _) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let original: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join(DECISION_PATH)).unwrap()).unwrap();
        for (case, field, value, expected) in [
            (
                "schema",
                "schemaVersion",
                serde_json::json!(255),
                "unsupported release decision schema version",
            ),
            (
                "digest",
                "digest",
                serde_json::json!("0".repeat(64)),
                "release decision digest does not match",
            ),
        ] {
            let mut wire = original.clone();
            wire[field] = value;
            let revision = replace_committed_decision(dir.path(), &wire);
            let out = external.path().join(format!("rejected-{case}-intent.json"));
            let result = plan(dir.path(), &revision, &out);
            assert!(!result.status.success(), "invalid Python {case} must fail");
            assert!(
                stderr_of(&result).contains(expected),
                "unexpected {case} diagnostic: {}",
                stderr_of(&result)
            );
            assert!(diagnostic_codes(&result).iter().any(|code| code == "E166"));
            assert!(!out.exists(), "invalid Python {case} must not authorize execution");
        }
    }

    #[test]
    fn python_stable_release_plan_rejects_digest_valid_foreign_ecosystem_roster() {
        let (dir, _) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let mut wire: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join(DECISION_PATH)).unwrap()).unwrap();
        wire["entries"][0]["package"] = "npm/stable-python".into();
        let entry: callisto_model::ReleaseDecisionEntry = serde_json::from_value(wire["entries"][0].clone()).unwrap();
        let consumed: Vec<String> = serde_json::from_value(wire["consumedChangesets"].clone()).unwrap();
        let forged = ReleaseDecisionV1::new(vec![entry]).unwrap().consuming(consumed);
        let wire = serde_json::to_value(forged).unwrap();
        let decoded: ReleaseDecisionV1 = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(decoded.entries()[0].target_version.grammar(), VersionGrammar::SemVer);
        let revision = replace_committed_decision(dir.path(), &wire);
        let out = external.path().join("foreign-ecosystem-intent.json");
        let result = plan(dir.path(), &revision, &out);
        assert!(
            !result.status.success(),
            "an npm roster cannot authorize the applied Python manifest"
        );
        assert!(
            diagnostic_codes(&result).iter().any(|code| code == "E165"),
            "this negative must reach the commit/domain cross-check: {}",
            stderr_of(&result)
        );
        assert!(!out.exists());
    }

    fn python_publishers(external: &Path, revision: &str) -> Rig {
        let mut rig = Rig::new(external, revision);
        let bare = bare_remote(external);
        rig.real_git_push(&bare);
        rig.set(
            "CALLISTO_TEST_PYPI_MARKER",
            external.join("pypi-published").to_str().unwrap(),
        );
        rig.set(
            "CALLISTO_TEST_PYPI_CALLS",
            external.join("pypi-calls.log").to_str().unwrap(),
        );
        for (program, body) in [
            ("curl", PYPI_CURL),
            ("python3", PYTHON_BUILD),
            ("python", PYTHON_BUILD),
            ("twine", TWINE_UPLOAD),
        ] {
            let path = rig.bin.join(program);
            write_fixture(&path, body);
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        rig
    }

    fn assert_python_receipt(path: &Path, intent: &ReleaseIntentV1, outcome: &str, revision: &str) {
        let bytes = fs::read(path).unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(wire["envelope"]["releaseSourceRevision"], revision);
        assert_eq!(wire["envelope"]["orchestrationRevision"], revision);
        assert_eq!(wire["intentDigest"], serde_json::to_value(intent.digest()).unwrap());
        let outcomes = wire["outcomes"].as_array().unwrap();
        assert_eq!(outcomes.len(), intent.operations().len());
        for entry in outcomes {
            assert_eq!(entry["operation"]["package"], PACKAGE);
            assert_eq!(entry["operation"]["version"], "0.2.0");
            assert_eq!(entry["outcome"]["kind"], outcome);
        }
        let receipt: ReleaseReceiptV1 = serde_json::from_slice(&bytes).unwrap();
        let roundtrip = serde_json::to_value(&receipt).unwrap();
        assert_eq!(roundtrip, wire);
        let mut registry_observations = 0;
        for observation in wire["observations"].as_array().unwrap() {
            let native: callisto_model::ReleaseOperationObservationV1 =
                serde_json::from_value(observation.clone()).unwrap();
            assert_eq!(native.operation().version.grammar(), VersionGrammar::Pep440);
            if let ProviderObservationV1::Exact {
                evidence: ProviderEvidenceV1::RegistryVersion { version, .. },
            } = native.observation()
            {
                registry_observations += 1;
                assert_eq!(version.grammar(), VersionGrammar::Pep440);
                assert_eq!(version.render(), "0.2.0");
            }
        }
        assert_eq!(registry_observations, 1);
    }

    /// The CI executor publishes only what a credential-free job sealed: with no manifest it builds nothing itself.
    #[test]
    fn a_python_release_with_no_manifest_is_refused_before_any_effect() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let intent_path = external.path().join("intent.json");
        let result = plan(dir.path(), &revision, &intent_path);
        assert!(result.status.success(), "Python plan failed: {}", stderr_of(&result));
        let rig = python_publishers(external.path(), &revision);
        let receipt = external.path().join("receipt.json");
        let run = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &[], None);
        assert!(!run.status.success());
        assert_eq!(diagnostic_codes(&run), ["E306"], "{}", stderr_of(&run));
        assert!(!receipt.exists());
        assert_eq!(rig.log_count("git push"), 0);
        let calls = fs::read_to_string(external.path().join("pypi-calls.log")).unwrap_or_default();
        assert!(calls.is_empty(), "nothing was built or uploaded: {calls}");
    }

    /// One file per name in `$CALLISTO_TEST_PYPI_STATE`: the index serves exactly what was uploaded.
    const PYPI_STATE_CURL: &str = r#"#!/bin/sh
set -eu
printf 'curl\n' >> "$CALLISTO_TEST_PYPI_CALLS"
set -- "$CALLISTO_TEST_PYPI_STATE"/*
if [ ! -e "$1" ]; then
  printf 'HTTP/2 404 Not Found\r\n\r\n'
  exit 0
fi
printf 'HTTP/2 200 OK\r\ncontent-type: application/vnd.pypi.simple.v1+json\r\n\r\n{"meta":{"api-version":"1.0"},"name":"stable-python","files":['
sep=''
for f in "$@"; do
  printf '%s{"filename":"%s","url":"https://files.example.invalid/x","hashes":{"sha256":"%s"},"yanked":false}' "$sep" "$(basename "$f")" "$(cat "$f")"
  sep=','
done
printf ']}'
"#;

    /// Uploads each named file in order, and dies with a 503 before the second one when told to.
    const PYPI_STATE_TWINE: &str = r#"#!/bin/sh
set -eu
[ "$1" = upload ] || exit 64
shift
printf 'twine %s\n' "$#" >> "$CALLISTO_TEST_PYPI_CALLS"
sent=0
for f in "$@"; do
  name=$(basename "$f")
  [ -f "$f" ] || exit 65
  [ ! -e "$CALLISTO_TEST_PYPI_STATE/$name" ] || { echo 'HTTPError: 400 File already exists' >&2; exit 1; }
  if [ "$sent" = 1 ] && [ -e "$CALLISTO_TEST_PYPI_FAIL" ]; then
    echo 'HTTPError: 503 Service Unavailable' >&2
    exit 1
  fi
  shasum -a 256 "$f" | cut -d' ' -f1 > "$CALLISTO_TEST_PYPI_STATE/$name"
  printf 'Uploading %s\n' "$name"
  sent=$((sent + 1))
done
"#;

    /// The build job's two steps: build every Python publish into `artifacts`, then seal the files in a manifest.
    fn build_and_seal(dir: &Path, rig: &Rig, intent: &Path, artifacts: &Path, manifest: &Path) {
        let built = rig_command(dir, dir, rig, TAG)
            .args(["release", "build-python", "--intent", intent.to_str().unwrap()])
            .args(["--artifact-dir", artifacts.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(built.status.success(), "build-python failed: {}", stderr_of(&built));
        let sealed = rig_command(dir, dir, rig, TAG)
            .args(["release", "artifact-manifest", "--intent", intent.to_str().unwrap()])
            .args(["--artifact-dir", artifacts.to_str().unwrap(), "--seal-python"])
            .args(["--out", manifest.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            sealed.status.success(),
            "artifact-manifest failed: {}",
            stderr_of(&sealed)
        );
    }

    #[test]
    fn python_release_uploads_the_files_a_credential_free_build_sealed() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let intent_path = external.path().join("intent.json");
        let result = plan(dir.path(), &revision, &intent_path);
        assert!(result.status.success(), "Python plan failed: {}", stderr_of(&result));
        let intent = assert_python_intent(&intent_path);
        let rig = python_publishers(external.path(), &revision);
        let artifacts = external.path().join("artifacts");
        fs::create_dir(&artifacts).unwrap();
        let manifest = external.path().join("manifest.json");
        build_and_seal(dir.path(), &rig, &intent_path, &artifacts, &manifest);

        // The generated workflow's `has_python` probe reads exactly these fields of the intent.
        let wire: serde_json::Value = serde_json::from_slice(&fs::read(&intent_path).unwrap()).unwrap();
        assert!(wire["operations"].as_array().unwrap().iter().any(|operation| {
            operation["id"]["role"]["kind"] == "registryPublish"
                && operation["id"]["package"].as_str().unwrap().starts_with("pypi/")
        }));
        let sealed: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        let files = sealed["distributions"][0]["files"].as_array().unwrap();
        assert_eq!(files.len(), 2, "{sealed}");
        assert_eq!(sealed["distributions"][0]["package"], PACKAGE);

        let receipt = external.path().join("receipt.json");
        let args = [
            "--artifact-manifest",
            manifest.to_str().unwrap(),
            "--artifact-dir",
            artifacts.to_str().unwrap(),
        ];
        let first = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &args, None);
        assert!(first.status.success(), "sealed execute failed: {}", stderr_of(&first));
        assert_python_receipt(&receipt, &intent, "published", &revision);
        let wire: serde_json::Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
        assert!(wire["envelope"]["artifactManifestDigest"].is_string(), "{wire}");

        let calls = fs::read_to_string(external.path().join("pypi-calls.log")).unwrap();
        let count = |prefix: &str| calls.lines().filter(|line| line.starts_with(prefix)).count();
        assert_eq!(count("python "), 1, "only the build job built: {calls}");
        assert_eq!(count("twine "), 1);

        fs::remove_file(&receipt).unwrap();
        let second = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &args, None);
        assert!(second.status.success(), "sealed rerun failed: {}", stderr_of(&second));
        assert_python_receipt(&receipt, &intent, "alreadySatisfied", &revision);
        let calls = fs::read_to_string(external.path().join("pypi-calls.log")).unwrap();
        assert_eq!(
            calls.lines().filter(|l| l.starts_with("python ")).count(),
            1,
            "a rerun builds nothing"
        );
        assert_eq!(
            calls.lines().filter(|l| l.starts_with("twine ")).count(),
            1,
            "a rerun uploads nothing"
        );
        assert_argv_within_allowlists(&rig.log, &rig.git_trace);
    }

    #[test]
    fn a_sealed_file_changed_after_sealing_stops_the_release_before_any_upload() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let intent_path = external.path().join("intent.json");
        let result = plan(dir.path(), &revision, &intent_path);
        assert!(result.status.success(), "Python plan failed: {}", stderr_of(&result));
        let rig = python_publishers(external.path(), &revision);
        let artifacts = external.path().join("artifacts");
        fs::create_dir(&artifacts).unwrap();
        let manifest = external.path().join("manifest.json");
        build_and_seal(dir.path(), &rig, &intent_path, &artifacts, &manifest);
        fs::write(artifacts.join("stable_python-0.2.0.tar.gz"), "tampered\n").unwrap();

        let receipt = external.path().join("receipt.json");
        let args = [
            "--artifact-manifest",
            manifest.to_str().unwrap(),
            "--artifact-dir",
            artifacts.to_str().unwrap(),
        ];
        let run = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &args, None);
        assert!(!run.status.success(), "a changed sealed file must stop the release");
        assert!(
            diagnostic_codes(&run).iter().any(|code| code == "E139"),
            "{}",
            stderr_of(&run)
        );
        assert!(!receipt.exists());
        let calls = fs::read_to_string(external.path().join("pypi-calls.log")).unwrap();
        assert_eq!(
            calls.lines().filter(|line| line.starts_with("twine ")).count(),
            0,
            "{calls}"
        );
    }

    #[test]
    fn a_sealed_manifest_without_its_directory_asks_for_the_directory_and_one_sealing_nothing_is_refused() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let intent_path = external.path().join("intent.json");
        let result = plan(dir.path(), &revision, &intent_path);
        assert!(result.status.success(), "Python plan failed: {}", stderr_of(&result));
        let rig = python_publishers(external.path(), &revision);
        let artifacts = external.path().join("artifacts");
        fs::create_dir(&artifacts).unwrap();
        let manifest = external.path().join("manifest.json");
        build_and_seal(dir.path(), &rig, &intent_path, &artifacts, &manifest);
        let receipt = external.path().join("receipt.json");

        let manifest_only = ["--artifact-manifest", manifest.to_str().unwrap()];
        let run = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &manifest_only, None);
        assert!(!run.status.success());
        assert_eq!(diagnostic_codes(&run), ["E233"], "{}", stderr_of(&run));

        let mut sealed: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        sealed.as_object_mut().unwrap().remove("distributions");
        let empty = external.path().join("empty-manifest.json");
        fs::write(&empty, serde_json::to_vec(&sealed).unwrap()).unwrap();
        let args = [
            "--artifact-manifest",
            empty.to_str().unwrap(),
            "--artifact-dir",
            artifacts.to_str().unwrap(),
        ];
        let run = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &args, None);
        assert!(!run.status.success());
        assert_eq!(diagnostic_codes(&run), ["E306"], "{}", stderr_of(&run));

        assert!(!receipt.exists());
        let calls = fs::read_to_string(external.path().join("pypi-calls.log")).unwrap_or_default();
        assert_eq!(calls.lines().filter(|line| line.starts_with("twine ")).count(), 0);
    }

    #[test]
    fn a_sealed_release_resumes_with_the_same_files_after_a_partial_upload() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let intent_path = external.path().join("intent.json");
        let result = plan(dir.path(), &revision, &intent_path);
        assert!(result.status.success(), "Python plan failed: {}", stderr_of(&result));
        let intent = assert_python_intent(&intent_path);
        let state = external.path().join("pypi-state");
        fs::create_dir_all(&state).unwrap();
        let fail = external.path().join("pypi-fail");
        fs::write(&fail, "").unwrap();
        let mut rig = python_publishers(external.path(), &revision);
        rig.set("CALLISTO_TEST_PYPI_STATE", state.to_str().unwrap());
        rig.set("CALLISTO_TEST_PYPI_FAIL", fail.to_str().unwrap());
        for (program, body) in [("curl", PYPI_STATE_CURL), ("twine", PYPI_STATE_TWINE)] {
            let path = rig.bin.join(program);
            write_fixture(&path, body);
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let artifacts = external.path().join("artifacts");
        fs::create_dir(&artifacts).unwrap();
        let manifest = external.path().join("manifest.json");
        build_and_seal(dir.path(), &rig, &intent_path, &artifacts, &manifest);

        let receipt = external.path().join("receipt.json");
        let args = [
            "--artifact-manifest",
            manifest.to_str().unwrap(),
            "--artifact-dir",
            artifacts.to_str().unwrap(),
        ];
        let first = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &args, None);
        assert!(!first.status.success(), "the dying upload must fail the run");
        fs::remove_file(&fail).unwrap();
        let second = execute_rig(dir.path(), &intent_path, &receipt, &rig, TAG, &args, None);
        assert!(second.status.success(), "the rerun failed: {}", stderr_of(&second));
        assert_python_receipt(&receipt, &intent, "published", &revision);
        let calls = fs::read_to_string(external.path().join("pypi-calls.log")).unwrap();
        let twine: Vec<_> = calls.lines().filter(|line| line.starts_with("twine ")).collect();
        assert_eq!(twine, ["twine 2", "twine 1"], "{calls}");
        assert_eq!(
            calls.lines().filter(|line| line.starts_with("python ")).count(),
            1,
            "only the build job built, not either execute run: {calls}"
        );
    }

    const PYPI_CURL: &str = r#"#!/bin/sh
set -eu
[ "$#" = 5 ] && [ "$1" = '-sS' ] && [ "$2" = '-i' ] && [ "$3" = '-H' ] \
  && [ "$4" = 'Accept: application/vnd.pypi.simple.v1+json' ] \
  && [ "$5" = 'https://pypi.org/simple/stable-python/' ] || exit 64
printf 'curl %s\n' "$*" >> "$CALLISTO_TEST_PYPI_CALLS"
if [ -f "$CALLISTO_TEST_PYPI_MARKER" ]; then
  printf 'HTTP/2 200 OK\r\ncontent-type: application/vnd.pypi.simple.v1+json\r\n\r\n'
  cat "$CALLISTO_TEST_PYPI_MARKER"
else
  printf 'HTTP/2 404 Not Found\r\n\r\n'
fi
"#;

    const PYTHON_BUILD: &str = r#"#!/bin/sh
set -eu
[ "$#" = 6 ] && [ "$1" = '-m' ] && [ "$2" = build ] && [ "$3" = '--sdist' ] \
  && [ "$4" = '--wheel' ] && [ "$5" = '--outdir' ] && [ -d "$6" ] || exit 64
grep -Fx 'name = "stable-python"' pyproject.toml >/dev/null
grep -Fx 'version = "0.2.0"' pyproject.toml >/dev/null
printf 'python build\n' >> "$CALLISTO_TEST_PYPI_CALLS"
printf 'fixture wheel\n' > "$6/stable_python-0.2.0-py3-none-any.whl"
printf 'fixture sdist\n' > "$6/stable_python-0.2.0.tar.gz"
"#;

    const TWINE_UPLOAD: &str = r#"#!/bin/sh
set -eu
[ "$#" = 3 ] && [ "$1" = upload ] || exit 64
case "$2" in */stable_python-0.2.0-py3-none-any.whl) ;; *) exit 64 ;; esac
case "$3" in */stable_python-0.2.0.tar.gz) ;; *) exit 64 ;; esac
[ -f "$2" ] && [ -f "$3" ] || exit 65
[ ! -e "$CALLISTO_TEST_PYPI_MARKER" ] || exit 66
printf 'twine upload\n' >> "$CALLISTO_TEST_PYPI_CALLS"
wheel_sha=$(shasum -a 256 "$2" | cut -d' ' -f1)
sdist_sha=$(shasum -a 256 "$3" | cut -d' ' -f1)
printf '{"meta":{"api-version":"1.0"},"name":"stable-python","files":[{"filename":"stable_python-0.2.0-py3-none-any.whl","url":"https://files.example.invalid/w","hashes":{"sha256":"%s"},"yanked":false},{"filename":"stable_python-0.2.0.tar.gz","url":"https://files.example.invalid/s","hashes":{"sha256":"%s"},"yanked":false}]}\n' "$wheel_sha" "$sdist_sha" > "$CALLISTO_TEST_PYPI_MARKER"
printf 'Uploading stable_python-0.2.0-py3-none-any.whl\nUploading stable_python-0.2.0.tar.gz\n'
"#;
}

/// An npm release whose package runs a `prepack` script: the credential-free pack job runs it once, and the executing
/// job publishes the sealed tarball without running it. Real `npm pack`; `npm view` and `npm publish` are fakes.
mod sealed_npm_release {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const REMOTE: &str = "https://github.com/example/stable-npm.git";
    const TAG: &str = "stable-npm@0.2.0";

    fn release_fixture() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        callisto_fixtures::git::init_repo(root);
        git(root, &["remote", "add", "origin", REMOTE]);
        fs::write(
            root.join("package.json"),
            "{\"name\":\"fixture-root\",\"version\":\"0.0.0\",\"private\":true,\"workspaces\":[\"packages/*\"]}\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("packages/stable-npm")).unwrap();
        fs::write(
            root.join("packages/stable-npm/package.json"),
            "{\"name\":\"stable-npm\",\"version\":\"0.1.0\",\"scripts\":{\"prepack\":\"echo prepack >> \\\"$CALLISTO_TEST_NPM_MARKER\\\"\"}}\n",
        )
        .unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "initial npm workspace"]);
        let init = callisto(root, &["init", "--yes", "--versioning", "independent"]);
        assert!(init.status.success(), "init failed: {}", stderr_of(&init));
        let config_path = root.join("callisto.toml");
        let config = fs::read_to_string(&config_path).unwrap();
        fs::write(
            &config_path,
            format!("{config}\n[[package]]\nmatch = \"npm/stable-npm\"\npublish-to = [\"npm\"]\n"),
        )
        .unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "configure npm release"]);
        let add = callisto(
            root,
            &[
                "add",
                "--package",
                "npm/stable-npm:minor",
                "--summary",
                "Ship stable npm",
            ],
        );
        assert!(add.status.success(), "add failed: {}", stderr_of(&add));
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "add changeset"]);
        let version = callisto(
            root,
            &["version", "--no-refresh-lockfiles", "--emit-decision", DECISION_PATH],
        );
        assert!(version.status.success(), "version failed: {}", stderr_of(&version));
        for entry in fs::read_dir(root.join(".changeset")).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().is_some_and(|name| name != "README.md")
                && path.extension().is_some_and(|extension| extension == "md")
            {
                fs::remove_file(path).unwrap();
            }
        }
        git(root, &["add", "-A"]);
        git(root, &["commit", "-m", "release stable-npm 0.2.0"]);
        let revision = git(root, &["rev-parse", "HEAD"]);
        git(root, &["checkout", "--detach", &revision]);
        (dir, revision)
    }

    /// Every `npm pack` is the real tool; `view` and `publish` answer from a marker file and log what they were given.
    const NPM: &str = r#"#!/bin/sh
set -eu
case "$1" in
  pack) exec "$CALLISTO_TEST_REAL_NPM" "$@" ;;
  view)
    printf 'view\n' >> "$CALLISTO_TEST_NPM_CALLS"
    if [ -f "$CALLISTO_TEST_NPM_PUBLISHED" ]; then
      printf '{"name":"stable-npm","version":"0.2.0"}\n'
    else
      printf '{"error":{"code":"E404","summary":"not found"}}\n'
      exit 1
    fi
    ;;
  publish)
    tarball=$2
    case "$tarball" in */stable-npm-0.2.0.tgz) ;; *) exit 64 ;; esac
    [ -f "$tarball" ] || exit 65
    case " $* " in *" --ignore-scripts "*) ;; *) exit 66 ;; esac
    printf 'publish %s\n' "$(shasum -a 256 "$tarball" | cut -d' ' -f1)" >> "$CALLISTO_TEST_NPM_CALLS"
    : > "$CALLISTO_TEST_NPM_PUBLISHED"
    printf '+ stable-npm@0.2.0\n'
    ;;
  *) exit 64 ;;
esac
"#;

    fn real_npm() -> String {
        let output = std::process::Command::new("sh")
            .args(["-c", "command -v npm"])
            .output()
            .unwrap();
        assert!(output.status.success(), "the npm e2e needs the real `npm` on PATH");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[test]
    fn a_packages_prepack_runs_in_the_pack_job_and_not_in_the_executing_job() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let intent = external.path().join("intent.json");
        let planned = callisto(
            dir.path(),
            &[
                "release",
                "plan",
                "--from-release-commit",
                &revision,
                "--decision",
                DECISION_PATH,
                "--out",
                intent.to_str().unwrap(),
            ],
        );
        assert!(planned.status.success(), "plan failed: {}", stderr_of(&planned));

        let marker = external.path().join("prepack-marker");
        let calls = external.path().join("npm-calls.log");
        let mut rig = Rig::new(external.path(), &revision);
        let bare = bare_remote(external.path());
        rig.real_git_push(&bare);
        rig.set("CALLISTO_TEST_NPM_MARKER", marker.to_str().unwrap());
        rig.set("CALLISTO_TEST_NPM_CALLS", calls.to_str().unwrap());
        rig.set(
            "CALLISTO_TEST_NPM_PUBLISHED",
            external.path().join("npm-published").to_str().unwrap(),
        );
        rig.set("CALLISTO_TEST_REAL_NPM", &real_npm());
        let shim = rig.bin.join("npm");
        fs::write(&shim, NPM).unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();

        let artifacts = external.path().join("artifacts");
        fs::create_dir(&artifacts).unwrap();
        let packed = rig_command(dir.path(), dir.path(), &rig, TAG)
            .args(["release", "pack-npm", "--intent", intent.to_str().unwrap()])
            .args(["--artifact-dir", artifacts.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(packed.status.success(), "pack-npm failed: {}", stderr_of(&packed));
        assert_eq!(
            fs::read_to_string(&marker).unwrap().lines().count(),
            1,
            "pack runs prepack"
        );
        let names: Vec<_> = fs::read_dir(&artifacts)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["stable-npm-0.2.0.tgz"], "only the tarball is left behind");

        let manifest = external.path().join("manifest.json");
        let sealed = rig_command(dir.path(), dir.path(), &rig, TAG)
            .args(["release", "artifact-manifest", "--intent", intent.to_str().unwrap()])
            .args(["--artifact-dir", artifacts.to_str().unwrap(), "--seal-npm"])
            .args(["--out", manifest.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            sealed.status.success(),
            "artifact-manifest failed: {}",
            stderr_of(&sealed)
        );
        let wire: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        let set = &wire["distributions"][0];
        assert_eq!(set["package"], "npm/stable-npm");
        assert_eq!(set["files"][0]["filename"], "stable-npm-0.2.0.tgz");
        let digest = set["files"][0]["digest"].as_str().unwrap().to_owned();

        let receipt = external.path().join("receipt.json");
        let args = [
            "--artifact-manifest",
            manifest.to_str().unwrap(),
            "--artifact-dir",
            artifacts.to_str().unwrap(),
        ];
        let executed = execute_rig(dir.path(), &intent, &receipt, &rig, TAG, &args, None);
        assert!(executed.status.success(), "execute failed: {}", stderr_of(&executed));
        assert!(receipt.exists());
        assert_eq!(
            fs::read_to_string(&marker).unwrap().lines().count(),
            1,
            "the executing job must not run the package's scripts"
        );
        let log = fs::read_to_string(&calls).unwrap();
        let published: Vec<_> = log.lines().filter(|line| line.starts_with("publish ")).collect();
        assert_eq!(published.len(), 1, "{log}");
        assert!(
            digest.contains(published[0].trim_start_matches("publish ")),
            "the published bytes are the sealed bytes: {log} vs {digest}"
        );
    }

    /// pnpm prints its error on stdout and nothing on stderr; the failure must still say what the tool said.
    #[test]
    fn a_failed_pack_shows_the_message_the_tool_printed_on_stdout() {
        let (dir, revision) = release_fixture();
        let external = tempfile::tempdir().unwrap();
        let intent = external.path().join("intent.json");
        let planned = callisto(
            dir.path(),
            &[
                "release",
                "plan",
                "--from-release-commit",
                &revision,
                "--decision",
                DECISION_PATH,
                "--out",
                intent.to_str().unwrap(),
            ],
        );
        assert!(planned.status.success(), "plan failed: {}", stderr_of(&planned));

        let rig = Rig::new(external.path(), &revision);
        let shim = rig.bin.join("npm");
        fs::write(
            &shim,
            "#!/bin/sh\nprintf 'ERR_PNPM_CANNOT_RESOLVE_WORKSPACE_PROTOCOL  Cannot resolve workspace protocol\\n'\nexit 1\n",
        )
        .unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
        let artifacts = external.path().join("artifacts");
        fs::create_dir(&artifacts).unwrap();
        let packed = rig_command(dir.path(), dir.path(), &rig, TAG)
            .args(["release", "pack-npm", "--intent", intent.to_str().unwrap()])
            .args(["--artifact-dir", artifacts.to_str().unwrap()])
            .output()
            .unwrap();
        let stderr = stderr_of(&packed);
        assert!(!packed.status.success(), "{stderr}");
        assert!(stderr.contains("E164"), "{stderr}");
        assert!(stderr.contains("exited with status 1"), "{stderr}");
        assert!(
            stderr.contains("ERR_PNPM_CANNOT_RESOLVE_WORKSPACE_PROTOCOL"),
            "the tool's own message must reach the user: {stderr}"
        );
    }
}
