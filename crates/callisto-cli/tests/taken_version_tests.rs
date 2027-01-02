//! `version` refuses to write a version that already has a tag: `release` would read it as released, and the consumed
//! changesets would never ship.
#[path = "common/release_harness.rs"]
mod release_harness;

use std::{fs, path::Path};

use callisto_fixtures::git::init_repo;
use release_harness::*;

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn commit(root: &Path, message: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", message]);
}

fn changeset(root: &Path, name: &str, package: &str) {
    write(
        root,
        &format!(".changeset/{name}.md"),
        &format!("---\n{package}: patch\n---\n\n{name}\n"),
    );
    commit(root, name);
}

/// Crates at 1.0.0, each tagged by `tag`, with `config` as `callisto.toml`.
fn workspace(crates: &[&str], config: &str, tag: impl Fn(&str) -> String) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    write(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
    );
    for name in crates {
        write(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\n"),
        );
        write(root, &format!("crates/{name}/src/lib.rs"), "\n");
    }
    callisto_fixtures::scaffold_callisto(root);
    write(root, "callisto.toml", config);
    commit(root, "1.0.0");
    for name in crates {
        git(root, &["tag", "-a", &tag(name), "-m", "release"]);
    }
    dir
}

/// Both the real run and `--dry-run` fail naming every tag in `tags`, and leave the tree as it was.
fn assert_refused(root: &Path, tags: &[&str]) {
    let head = git(root, &["rev-parse", "HEAD"]);
    for args in [
        &["version", "--no-refresh-lockfiles"][..],
        &["version", "--dry-run"][..],
    ] {
        let out = callisto(root, args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{args:?} succeeded");
        assert!(stderr.contains("E207"), "{stderr}");
        for tag in tags {
            assert!(stderr.contains(tag), "{tag} not named: {stderr}");
        }
        assert_eq!(git(root, &["status", "--porcelain"]), "", "{args:?} wrote something");
        assert_eq!(git(root, &["for-each-ref", "refs/worktree/"]), "");
        assert_eq!(git(root, &["rev-parse", "HEAD"]), head);
    }
}

fn version(root: &Path) {
    let out = callisto(root, &["version", "--no-refresh-lockfiles"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_hotfix_released_on_another_branch_refuses_until_it_is_merged_back() {
    let dir = workspace(&["core"], "", |name| format!("{name}@1.0.0"));
    let root = dir.path();
    git(root, &["switch", "-q", "-c", "hotfix"]);
    changeset(root, "hotfix", "core");
    version(root);
    commit(root, "release 1.0.1");
    git(root, &["tag", "-a", "core@1.0.1", "-m", "release"]);
    git(root, &["switch", "-q", "main"]);
    changeset(root, "pending", "core");

    assert_refused(root, &["core@1.0.1"]);

    git(root, &["merge", "-q", "--no-edit", "hotfix"]);
    version(root);
    let manifest = fs::read_to_string(root.join("crates/core/Cargo.toml")).unwrap();
    assert!(manifest.contains("version = \"1.0.2\""), "{manifest}");
}

#[test]
fn a_tag_on_head_refuses_through_a_custom_template() {
    let config = "[[package]]\nmatch = \"cargo/core\"\ntag-template = \"v{version}\"\n";
    let dir = workspace(&["core"], config, |_| "v1.0.0".to_owned());
    let root = dir.path();
    changeset(root, "pending", "core");
    git(root, &["tag", "-a", "v1.0.1", "-m", "release"]);

    assert_refused(root, &["v1.0.1"]);
}

#[test]
fn a_taken_version_of_a_fixed_group_sibling_or_a_dependent_refuses_the_whole_run() {
    let group = "[[fixed-group]]\nname = \"g\"\nmembers = [\"cargo/core\", \"cargo/extra\"]\n";
    let dir = workspace(&["core", "extra"], group, |name| format!("{name}@1.0.0"));
    let root = dir.path();
    changeset(root, "pending", "core");
    git(root, &["tag", "-a", "extra@1.0.1", "-m", "release"]);
    assert_refused(root, &["extra@1.0.1"]);

    let cascade = "[cascade]\nmode = \"always\"\n";
    let dir = workspace(&["core", "extra"], cascade, |name| format!("{name}@1.0.0"));
    let root = dir.path();
    write(
        root,
        "crates/extra/Cargo.toml",
        "[package]\nname = \"extra\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n\
         [dependencies]\ncore = { path = \"../core\", version = \"1.0.0\" }\n",
    );
    commit(root, "depend on core");
    changeset(root, "pending", "core");
    git(root, &["tag", "-a", "extra@1.0.1", "-m", "release"]);
    assert_refused(root, &["extra@1.0.1"]);
}
