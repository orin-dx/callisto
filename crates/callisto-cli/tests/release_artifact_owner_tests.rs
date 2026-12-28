//! An artifact slot names the package that built it, which need not be the product.
#[path = "common/release_harness.rs"]
mod release_harness;

use std::{fs, path::Path};

use release_harness::*;
use tempfile::TempDir;

/// Product `core` plus a `plugin` crate that ships `plugin.wasm` on the product's
/// release. Only `core` has a changeset; `plugin` is released only via the group.
fn plugin_artifact_fixture(plugin_in_fixed_group: bool) -> (TempDir, String) {
    release_fixture(plugin_in_fixed_group, false, true)
}

/// `changelog_key` points `[changelog] repository` at `example/elsewhere`; `origin` adds the GitHub remote.
fn release_fixture(plugin_in_fixed_group: bool, changelog_key: bool, origin: bool) -> (TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    if origin {
        git(
            root,
            &["remote", "add", "origin", "https://github.com/example/core-crate.git"],
        );
    }
    let changelog_table = if changelog_key {
        "\n[changelog]\nrepository = \"example/elsewhere\"\n"
    } else {
        ""
    };
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/core\", \"crates/plugin\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    for (dir_name, name) in [("core", "core-crate"), ("plugin", "plugin-crate")] {
        fs::create_dir_all(root.join(format!("crates/{dir_name}/src"))).unwrap();
        fs::write(
            root.join(format!("crates/{dir_name}/Cargo.toml")),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        )
        .unwrap();
        fs::write(root.join(format!("crates/{dir_name}/src/lib.rs")), "").unwrap();
    }
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "initial workspace"]);
    git(root, &["tag", "core-crate@0.1.0"]);
    git(root, &["tag", "plugin-crate@0.1.0"]);

    let init = callisto(root, &["init", "--yes", "--versioning", "independent"]);
    assert!(init.status.success(), "init: {}", String::from_utf8_lossy(&init.stderr));
    let config = fs::read_to_string(root.join("callisto.toml")).unwrap();
    let group = if plugin_in_fixed_group {
        "\n[[fixed-group]]\nname = \"product\"\nmembers = [\"cargo/core-crate\", \"cargo/plugin-crate\"]\n"
    } else {
        ""
    };
    fs::write(
        root.join("callisto.toml"),
        format!(
            "{config}{changelog_table}\n[release]\nproduct-package = \"cargo/core-crate\"\n\n\
             [[release.artifact]]\npackage = \"cargo/core-crate\"\ntarget = \"x86_64-unknown-linux-gnu\"\nasset-name = \"core-linux.tar.gz\"\n\n\
             [[release.artifact]]\npackage = \"cargo/plugin-crate\"\ntarget = \"wasm32-wasip1\"\nasset-name = \"plugin.wasm\"\n\n\
             [[package]]\nmatch = \"cargo/core-crate\"\npublish-to = [\"crates-io\", \"github-release\"]\n{group}"
        ),
    )
    .unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "configure callisto"]);

    let add = callisto(
        root,
        &["add", "--package", "cargo/core-crate:minor", "--summary", "Ship"],
    );
    assert!(add.status.success(), "add: {}", String::from_utf8_lossy(&add.stderr));
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "add changeset"]);
    let version = callisto(root, &["version", "--emit-decision", DECISION_PATH]);
    assert!(
        version.status.success(),
        "version: {}",
        String::from_utf8_lossy(&version.stderr)
    );
    for entry in fs::read_dir(root.join(".changeset")).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().is_some_and(|n| n != "README.md") && path.extension().is_some_and(|e| e == "md") {
            fs::remove_file(path).unwrap();
        }
    }
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "release"]);
    let release_commit = git(root, &["rev-parse", "HEAD"]);
    git(root, &["checkout", "--detach", &release_commit]);
    (dir, release_commit)
}

fn plan(root: &Path, out: &Path, commit: &str) -> std::process::Output {
    callisto(
        root,
        &[
            "release",
            "plan",
            "--from-release-commit",
            commit,
            "--decision",
            DECISION_PATH,
            "--orchestration-revision",
            commit,
            "--artifact-repository",
            "example/core-crate",
            "--out",
            out.to_str().unwrap(),
        ],
    )
}

#[test]
fn a_plugin_artifact_is_owned_by_the_package_that_builds_it() {
    let (dir, commit) = plugin_artifact_fixture(true);
    let external = tempfile::tempdir().unwrap();
    let intent_path = external.path().join("intent.json");
    let out = plan(dir.path(), &intent_path, &commit);
    assert!(out.status.success(), "plan: {}", String::from_utf8_lossy(&out.stderr));

    let intent: serde_json::Value = serde_json::from_slice(&fs::read(&intent_path).unwrap()).unwrap();
    let owner_of = |asset: &str| {
        intent["artifactSlots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|slot| slot["assetName"] == asset)
            .unwrap_or_else(|| panic!("no slot for {asset}: {intent}"))["package"]
            .to_string()
    };
    assert!(
        owner_of("plugin.wasm").contains("plugin-crate"),
        "{}",
        owner_of("plugin.wasm")
    );
    assert!(
        owner_of("core-linux.tar.gz").contains("core-crate"),
        "{}",
        owner_of("core-linux.tar.gz")
    );
}

/// The release goes to origin's GitHub repository.
#[test]
fn a_release_plans_against_origin() {
    let (dir, commit) = release_fixture(true, false, true);
    let external = tempfile::tempdir().unwrap();
    let intent_path = external.path().join("intent.json");
    let out = plan(dir.path(), &intent_path, &commit);
    assert!(out.status.success(), "plan: {}", String::from_utf8_lossy(&out.stderr));
    let intent: serde_json::Value = serde_json::from_slice(&fs::read(&intent_path).unwrap()).unwrap();
    let repository = intent["artifactSlots"][0]["attestationPolicy"]["repository"].to_string();
    assert!(repository.contains("example/core-crate"), "{intent}");
}

#[test]
fn a_release_without_a_github_origin_fails_with_e198() {
    let (dir, commit) = release_fixture(true, false, false);
    let external = tempfile::tempdir().unwrap();
    let out = plan(dir.path(), &external.path().join("intent.json"), &commit);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "plan must fail");
    assert!(stderr.contains("E198"), "expected E198, got: {stderr}");
}

/// `[changelog] repository` moves the changelog's links only: the release still goes to `origin`.
#[test]
fn changelog_repository_moves_changelog_links_but_not_the_release() {
    let (dir, commit) = release_fixture(true, true, true);
    let changelog = fs::read_to_string(dir.path().join("crates/core/CHANGELOG.md")).unwrap();
    assert!(
        changelog.contains("https://github.com/example/elsewhere/compare/core-crate@0.1.0...core-crate@0.2.0"),
        "{changelog}"
    );
    let external = tempfile::tempdir().unwrap();
    let intent_path = external.path().join("intent.json");
    let out = plan(dir.path(), &intent_path, &commit);
    assert!(out.status.success(), "plan: {}", String::from_utf8_lossy(&out.stderr));
    let intent: serde_json::Value = serde_json::from_slice(&fs::read(&intent_path).unwrap()).unwrap();
    for slot in intent["artifactSlots"].as_array().unwrap() {
        assert_eq!(
            slot["attestationPolicy"]["repository"], "example/core-crate",
            "{intent}"
        );
    }

    let (dir, commit) = release_fixture(true, true, false);
    let out = plan(dir.path(), &external.path().join("other.json"), &commit);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && stderr.contains("E198"), "{stderr}");
}

// A push checkout leaves HEAD on the branch; generated workflows check out the commit so `plan` can run.
#[test]
fn plan_from_an_attached_head_fails_with_e170() {
    let (dir, commit) = plugin_artifact_fixture(true);
    git(dir.path(), &["switch", "-C", "main"]);
    let external = tempfile::tempdir().unwrap();
    let out = plan(dir.path(), &external.path().join("intent.json"), &commit);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(stderr.contains("E170"), "expected E170, got: {stderr}");
    assert!(stderr.contains("detached HEAD"), "{stderr}");
}

#[test]
fn an_artifact_whose_package_is_not_released_is_a_config_error_not_a_defect() {
    let (dir, commit) = plugin_artifact_fixture(false);
    let external = tempfile::tempdir().unwrap();
    let out = plan(dir.path(), &external.path().join("intent.json"), &commit);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "plan must fail");
    assert!(stderr.contains("E179"), "expected E179, got: {stderr}");
    assert!(
        !stderr.contains("E171"),
        "must not be reported as an internal defect: {stderr}"
    );
}

// A preview needs no `origin`, even when the release builds artifacts.
#[test]
fn a_preview_without_origin_plans_an_artifact_release() {
    let (dir, _) = plugin_artifact_fixture(true);
    git(dir.path(), &["remote", "remove", "origin"]);
    let out = callisto(dir.path(), &["release", "--dry-run"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "preview must succeed without origin: {stderr}");
    let plan: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(plan["dryRun"], true, "{plan}");
    assert!(plan["digest"].is_string(), "{plan}");
    assert!(!stderr.contains("E170"), "stderr: {stderr}");

    let run = callisto(dir.path(), &["release"]);
    assert!(!run.status.success(), "the real run still needs origin");
    // A workspace that declares artifact slots cannot release locally at all (E239), whatever `origin` says.
    assert!(
        String::from_utf8_lossy(&run.stderr).contains("E239"),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

// Without origin the preview still plans: only a real run needs a destination.
#[test]
fn a_preview_without_origin_still_reports_unbound_assets() {
    let (dir, _) = release_fixture(true, false, false);
    let out = callisto(dir.path(), &["release", "--dry-run"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "preview must succeed: {stderr}");
    assert!(!stderr.contains("E198"), "stderr: {stderr}");
    // The configured assets are reported as having no destination, not silently dropped.
    let plan: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let text = plan.to_string();
    assert!(
        text.contains("core-linux.tar.gz") && text.contains("plugin.wasm"),
        "{plan}"
    );
    assert!(text.contains("artifact-without-forge-destination"), "{plan}");
    assert!(!text.contains("product-artifact-owner-without-product"), "{plan}");
}

// Owner validation does not depend on a destination: an artifact whose package is not released still fails a preview.
#[test]
fn a_preview_without_a_destination_still_rejects_an_unreleased_artifact_owner() {
    let (dir, _) = release_fixture(false, false, false);
    let out = callisto(dir.path(), &["release", "--dry-run"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "preview must fail");
    assert!(stderr.contains("E179"), "expected E179, got: {stderr}");
}

// An origin that cannot be read prints nothing, not git's own error, while the preview still plans.
#[test]
fn a_preview_with_an_unreachable_origin_prints_no_git_error() {
    let (dir, _) = plugin_artifact_fixture(true);
    git(
        dir.path(),
        &["remote", "set-url", "origin", "git@github.com:example/core-crate.git"],
    );
    let out = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args([
            "--format",
            "json",
            "--cwd",
            dir.path().to_str().unwrap(),
            "release",
            "--dry-run",
        ])
        .env("GIT_SSH_COMMAND", "false")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "the preview must still plan: {stderr}");
    assert!(
        !stderr.contains("fatal:") && !stderr.contains("Could not read from remote repository"),
        "the origin probe must stay quiet: {stderr}"
    );
}

// `--artifact-repository` alone is checked in code, not by clap: a source with `[release]` fails with E231, a usage error.
#[test]
fn plan_with_only_the_artifact_repository_fails_with_e231() {
    let (dir, commit) = plugin_artifact_fixture(true);
    let external = tempfile::tempdir().unwrap();
    let out = callisto(
        dir.path(),
        &[
            "release",
            "plan",
            "--from-release-commit",
            &commit,
            "--decision",
            DECISION_PATH,
            "--artifact-repository",
            "example/core-crate",
            "--out",
            external.path().join("intent.json").to_str().unwrap(),
        ],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "stderr: {stderr}");
    assert!(stderr.contains("E231"), "expected E231, got: {stderr}");
}

// Every route fails with E266 for a shallow repository, not a lower-level read failure.
#[test]
fn plan_from_a_release_commit_in_a_shallow_clone_fails_with_e266() {
    let (dir, commit) = plugin_artifact_fixture(true);
    let shallow = tempfile::tempdir().unwrap();
    git(shallow.path(), &["init", "-q"]);
    git(
        shallow.path(),
        &["fetch", "-q", "--depth", "1", dir.path().to_str().unwrap(), &commit],
    );
    git(shallow.path(), &["checkout", "-q", "--detach", "FETCH_HEAD"]);
    let external = tempfile::tempdir().unwrap();
    let out = plan(shallow.path(), &external.path().join("intent.json"), &commit);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "plan must fail");
    assert!(stderr.contains("E266"), "expected E266, got: {stderr}");
}

// And with E265 for a repository that is not SHA-1.
#[test]
fn plan_from_a_release_commit_in_a_sha256_repository_fails_with_e265() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "--object-format=sha256"]);
    fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("src/lib.rs"), "").unwrap();
    let external = tempfile::tempdir().unwrap();
    let out = plan(
        dir.path(),
        &external.path().join("intent.json"),
        "0123456789abcdef0123456789abcdef01234567",
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "plan must fail");
    assert!(stderr.contains("E265"), "expected E265, got: {stderr}");
}
