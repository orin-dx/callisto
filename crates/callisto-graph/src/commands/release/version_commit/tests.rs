use std::path::Path;

use super::*;
use crate::commands::release::tests::{fixture, RealGitRunner};
use crate::IgnoreWalkLocator;

fn git(root: &Path, args: &[&str]) -> String {
    let output = callisto_fixtures::git::git_command()
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn commit_all(root: &Path, message: &str) -> String {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", message]);
    git(root, &["rev-parse", "HEAD"])
}

fn moved(root: &Path) -> Vec<(String, Option<String>)> {
    let workspace = Workspace::load(root.to_path_buf(), &IgnoreWalkLocator::new(root), &RealGitRunner).unwrap();
    let decision = crate::commands::release_decision::derive_release_roster(&workspace, &[], &BTreeSet::new())
        .unwrap()
        .expect("unreleased packages");
    packages_moved_past_their_version(&workspace, &decision, &BTreeSet::new())
        .unwrap()
        .into_iter()
        .flat_map(|moved| {
            let commit = moved.version_commit;
            moved
                .packages
                .into_iter()
                .map(move |package| (package.to_string(), commit.clone()))
        })
        .collect()
}

/// A workspace whose members `a` and `b` inherit `1.0.0` from the root, committed once.
fn inheriting_workspace(root: &Path) -> String {
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"3\"\n\n[workspace.package]\nversion = \"1.0.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    for name in ["a", "b"] {
        std::fs::create_dir_all(root.join(format!("crates/{name}/src"))).unwrap();
        std::fs::write(
            root.join(format!("crates/{name}/Cargo.toml")),
            format!("[package]\nname = \"{name}\"\nversion.workspace = true\nedition.workspace = true\n"),
        )
        .unwrap();
        std::fs::write(root.join(format!("crates/{name}/src/lib.rs")), "\n").unwrap();
    }
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    commit_all(root, "workspace")
}

/// Real git that records the subcommand of every call.
struct Counting(std::sync::Mutex<Vec<String>>);

impl callisto_model::CommandRunner for Counting {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.0
            .lock()
            .unwrap()
            .push(callisto_fixtures::git::subcommand(args).unwrap_or_default().to_owned());
        RealGitRunner.run(program, args, cwd)
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.0
            .lock()
            .unwrap()
            .push(callisto_fixtures::git::subcommand(args).unwrap_or_default().to_owned());
        RealGitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

/// `count` crates that each set their own version in one commit, then one commit in the last crate.
fn crates_with_one_late_change(root: &Path, count: usize) {
    let members: Vec<String> = (0..count).map(|index| format!("\"crates/m{index}\"")).collect();
    std::fs::write(
        root.join("Cargo.toml"),
        format!("[workspace]\nmembers = [{}]\nresolver = \"3\"\n", members.join(", ")),
    )
    .unwrap();
    for index in 0..count {
        std::fs::create_dir_all(root.join(format!("crates/m{index}/src"))).unwrap();
        std::fs::write(
            root.join(format!("crates/m{index}/Cargo.toml")),
            format!("[package]\nname = \"m{index}\"\nversion = \"1.0.0\"\nedition = \"2024\"\n"),
        )
        .unwrap();
        std::fs::write(root.join(format!("crates/m{index}/src/lib.rs")), "\n").unwrap();
    }
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    commit_all(root, "crates");
    std::fs::write(
        root.join(format!("crates/m{}/src/lib.rs", count - 1)),
        "pub fn late() {}\n",
    )
    .unwrap();
    commit_all(root, "late change");
}

/// Calls made by the version-commit check, by subcommand, and the packages it reports.
fn calls_for(count: usize) -> (Vec<String>, Vec<String>) {
    let (dir, _) = fixture();
    let root = dir.path();
    crates_with_one_late_change(root, count);
    let runner = Counting(std::sync::Mutex::new(Vec::new()));
    let workspace = Workspace::load(root.to_path_buf(), &IgnoreWalkLocator::new(root), &runner).unwrap();
    let decision = crate::commands::release_decision::derive_release_roster(&workspace, &[], &BTreeSet::new())
        .unwrap()
        .expect("unreleased packages");
    runner.0.lock().unwrap().clear();
    let reported = packages_moved_past_their_version(&workspace, &decision, &BTreeSet::new())
        .unwrap()
        .into_iter()
        .flat_map(|moved| moved.packages.into_iter().map(|package| package.to_string()))
        .collect();
    let calls = runner.0.lock().unwrap().clone();
    (calls, reported)
}

/// The commit history is read once and the commits' manifests in a fixed number of reads, however many packages
/// release, and only the package that changed is reported.
#[test]
fn the_check_spawns_a_fixed_number_of_git_processes_for_any_package_count() {
    for count in [3, 12] {
        let (calls, reported) = calls_for(count);
        let count_of = |subcommand: &str| calls.iter().filter(|call| *call == subcommand).count();
        assert_eq!(count_of("log"), 1, "{count} packages: {calls:?}");
        assert!(count_of("cat-file") <= 3, "{count} packages: {calls:?}");
        assert_eq!(reported, [format!("cargo/m{}", count - 1)], "{count} packages");
    }
}

#[test]
fn a_package_untouched_since_its_version_commit_is_not_reported() {
    let (dir, _) = fixture();
    assert!(moved(dir.path()).is_empty());
}

#[test]
fn a_later_commit_in_the_package_is_reported_with_the_version_commit() {
    let (dir, _) = fixture();
    let version_commit = git(dir.path(), &["rev-parse", "HEAD"]);
    std::fs::write(dir.path().join("NOTES.md"), "later\n").unwrap();
    commit_all(dir.path(), "later");
    assert_eq!(
        moved(dir.path()),
        vec![("cargo/release-fixture".to_owned(), Some(version_commit))]
    );
}

#[test]
fn a_commit_in_another_package_is_not_a_move() {
    let (dir, _) = fixture();
    let root = dir.path();
    let version_commit = inheriting_workspace(root);
    std::fs::write(root.join("crates/b/src/lib.rs"), "pub fn b() {}\n").unwrap();
    commit_all(root, "change b");
    assert_eq!(moved(root), vec![("cargo/b".to_owned(), Some(version_commit))]);
}

#[test]
fn an_inherited_version_is_located_at_the_workspace_manifest_that_set_it() {
    let (dir, _) = fixture();
    let root = dir.path();
    let version_commit = inheriting_workspace(root);
    std::fs::write(root.join("crates/a/src/lib.rs"), "pub fn a() {}\n").unwrap();
    commit_all(root, "change a");
    assert_eq!(
        moved(root),
        vec![("cargo/a".to_owned(), Some(version_commit))],
        "a package that inherits its version is checked like any other"
    );
}

#[test]
fn a_version_set_long_ago_is_still_found() {
    let (dir, _) = fixture();
    let root = dir.path();
    let version_commit = git(root, &["rev-parse", "HEAD"]);
    let manifest = root.join("Cargo.toml");
    let original = std::fs::read_to_string(&manifest).unwrap();
    for index in 0..105 {
        std::fs::write(&manifest, format!("{original}\n# edit {index}\n")).unwrap();
        commit_all(root, "touch the manifest");
    }
    assert_eq!(
        moved(root),
        vec![("cargo/release-fixture".to_owned(), Some(version_commit))],
        "more than a hundred manifest edits above the version commit must not hide it"
    );
}

#[test]
fn a_version_set_in_the_root_commit_is_found_when_git_hides_root_diffs() {
    let (dir, _) = fixture();
    let root = dir.path();
    git(root, &["config", "log.showRoot", "false"]);
    let version_commit = git(root, &["rev-parse", "HEAD"]);
    assert_eq!(git(root, &["rev-list", "--max-parents=0", "HEAD"]), version_commit);
    let manifest = root.join("Cargo.toml");
    let original = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, format!("{original}\n# edit\n")).unwrap();
    commit_all(root, "touch the manifest");
    assert_eq!(
        moved(root),
        vec![("cargo/release-fixture".to_owned(), Some(version_commit))]
    );
}

#[test]
fn a_release_branch_merged_after_unrelated_trunk_commits_is_not_a_move() {
    let (dir, _) = fixture();
    let root = dir.path();
    git(root, &["switch", "-q", "-c", "trunk"]);
    git(root, &["switch", "-q", "-c", "release"]);
    let manifest = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text.replace("1.2.3", "1.3.0")).unwrap();
    commit_all(root, "release 1.3.0");
    git(root, &["switch", "-q", "trunk"]);
    std::fs::write(root.join("NOTES.md"), "trunk moved on\n").unwrap();
    commit_all(root, "trunk moved on");
    git(root, &["merge", "-q", "--no-ff", "-m", "merge the release", "release"]);
    assert!(
        moved(root).is_empty(),
        "HEAD is the merge that landed the version, so nothing differs from the commit that set it"
    );
}

#[test]
fn a_version_no_commit_set_is_reported_without_a_commit() {
    let (dir, _) = fixture();
    let root = dir.path();
    let manifest = root.join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let bumped = text.replacen("version = \"", "version = \"9", 1);
    std::fs::write(&manifest, bumped).unwrap();
    // Uncommitted: no commit holds this version, so the guard cannot say it is unchanged.
    assert!(moved(root).iter().all(|(_, commit)| commit.is_none()));
}

/// A package whose first directory changed still consumes its second directory's pair, so the next package reads
/// its own ids.
#[test]
fn a_changed_directory_does_not_shift_the_next_packages_ids() {
    // Package P has two directories (the first differs, the second is equal); package Q has one (it differs).
    let mut ids = vec![Some(1), Some(2), Some(3), Some(3), Some(4), Some(5)].into_iter();
    assert!(!pairs_match(&mut ids, 2));
    assert!(!pairs_match(&mut ids, 1));
    assert_eq!(ids.next(), None, "every id is consumed");
}

#[test]
fn equal_pairs_match_and_missing_ids_compare_equal() {
    let mut ids = vec![Some(7), Some(7), None, None].into_iter();
    assert!(pairs_match(&mut ids, 2));
}

#[test]
fn dual_manifest_package_reports_all_non_resumable_distributions_when_moved() {
    let (dir, _) = fixture();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"pkg\"]\nresolver = \"3\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("pkg/src")).unwrap();
    std::fs::write(
        root.join("pkg/Cargo.toml"),
        "[package]\nname = \"dual\"\nversion = \"1.2.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    std::fs::write(root.join("pkg/package.json"), r#"{"name":"dual","version":"1.2.0"}"#).unwrap();
    std::fs::write(root.join("pkg/src/lib.rs"), "pub fn v1() {}\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    let version_commit = commit_all(root, "release dual 1.2.0");

    std::fs::write(root.join("pkg/src/lib.rs"), "pub fn v2() {}\n").unwrap();
    commit_all(root, "modify dual after version commit");

    let reported = moved(root);
    assert!(
        reported.contains(&("cargo/dual".to_owned(), Some(version_commit.clone()))),
        "expected cargo/dual in {reported:?}"
    );
    assert!(
        reported.contains(&("npm/dual".to_owned(), Some(version_commit))),
        "expected npm/dual in {reported:?}"
    );
}
