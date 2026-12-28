use super::*;

#[test]
fn a_subject_names_its_pull_request_in_either_merge_style() {
    assert_eq!(
        pull_request_of("Merge pull request #479 from orin-dx/feat/pr-labels"),
        Some(479)
    );
    assert_eq!(pull_request_of("feat(cli): label the release PR (#12)"), Some(12));
    assert_eq!(pull_request_of("fix: a thing (see #5) later"), None);
    assert_eq!(pull_request_of("chore: plain subject"), None);
    assert_eq!(pull_request_of("Merge branch 'main' into feat/x"), None);
}

/// Real merge commits: the changeset arrives on a branch and the merge commit names the pull request.
#[test]
fn real_merge_commits_name_the_pull_request_of_each_changeset() {
    use callisto_fixtures::git::{init_repo, run_git, GitRunner};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join("README.md"), "x\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "init"]);
    run_git(root, &["switch", "-q", "-c", "feature"]);
    std::fs::write(root.join(".changeset/one.md"), "a\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "add one"]);
    run_git(root, &["switch", "-q", "main"]);
    run_git(
        root,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge pull request #7 from o/feature",
            "feature",
        ],
    );
    std::fs::write(root.join(".changeset/two.md"), "b\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "direct push, no pull request"]);

    let git = GitAccess::new(root, &GitRunner);
    let found = changeset_pull_requests(&git, Path::new(".changeset")).unwrap();

    assert_eq!(found.get("one"), Some(&7));
    assert_eq!(found.get("two"), None);
}

/// Git quotes a non-ASCII or `"` file name unless `-z` is given, and a subject may hold any character but NUL.
#[test]
fn odd_subjects_and_file_names_keep_their_pull_request() {
    use callisto_fixtures::git::{init_repo, run_git, GitRunner};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join("README.md"), "x\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "init"]);
    std::fs::write(root.join(".changeset/brave-ü \"fox\".md"), "a\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "feat: \u{1} odd (#8)"]);
    std::fs::write(root.join(".changeset/calm-owl.md"), "b\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "fix: \u{1}\n\nbody (#2)"]);

    let git = GitAccess::new(root, &GitRunner);
    let found = changeset_pull_requests(&git, Path::new(".changeset")).unwrap();

    assert_eq!(found.get("brave-ü \"fox\""), Some(&8));
    assert_eq!(found.get("calm-owl"), None);
}

#[test]
fn a_repository_with_no_commit_has_no_pull_requests() {
    use callisto_fixtures::git::{init_repo, GitRunner};

    let dir = tempfile::tempdir().unwrap();
    init_repo(dir.path());
    let git = GitAccess::new(dir.path(), &GitRunner);

    assert!(changeset_pull_requests(&git, Path::new(".changeset"))
        .unwrap()
        .is_empty());
}

/// Versioning deletes a released changeset and `callisto add` can reuse its name, so the file that exists now is
/// the newest addition, not the oldest.
fn entry(subject: &str, files: &[&str]) -> FirstParentAddition {
    FirstParentAddition {
        subject: subject.to_owned(),
        files: files.iter().map(std::path::PathBuf::from).collect(),
    }
}

#[test]
fn a_reused_changeset_name_keeps_the_newest_pull_request() {
    let log = [
        entry("Merge pull request #90 from o/new", &[".changeset/keen-cheetahs.md"]),
        entry("Merge pull request #12 from o/old", &[".changeset/keen-cheetahs.md"]),
    ];
    assert_eq!(
        changeset_prs(&log, Path::new(".changeset")).get("keen-cheetahs"),
        Some(&90)
    );
}

#[test]
fn only_direct_markdown_children_of_changesets_dir_are_attributed() {
    let log = [
        entry(
            "Merge pull request #50 from o/nested",
            &[".changeset/sub/fix.md", ".changeset/README.md"],
        ),
        entry(
            "Merge pull request #42 from o/feat",
            &[
                ".changeset/fix.md",
                ".changeset/README.md",
                ".changeset/config.json",
                ".changeset/sub/nested.md",
                ".changeset/pre/archived.md",
                "other/outside.md",
            ],
        ),
    ];
    let found = changeset_prs(&log, Path::new(".changeset"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found.get("fix"), Some(&42));
}

#[test]
fn each_changeset_maps_to_the_pull_request_that_added_it() {
    let log = [
        entry(
            "Merge pull request #481 from o/b",
            &[".changeset/a.md", ".changeset/b.md"],
        ),
        entry("Merge pull request #480 from o/a", &[".changeset/c.md"]),
        entry("Merge branch 'main' into x", &[".changeset/d.md"]),
    ];
    let found = changeset_prs(&log, Path::new(".changeset"));
    assert_eq!(found.get("a"), Some(&481));
    assert_eq!(found.get("b"), Some(&481));
    assert_eq!(found.get("c"), Some(&480));
    assert_eq!(found.get("d"), None);
}

/// A changeset added by the first commit, by a merge or by a rename keeps its pull request, by default and under
/// `log.diffMerges=off` and `log.showRoot=false`.
#[test]
fn changeset_pull_requests_read_root_merge_and_rename_additions_under_log_config() {
    use callisto_fixtures::git::{init_repo, run_git, GitRunner};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    init_repo(root);
    run_git(root, &["config", "log.diffMerges", "off"]);
    run_git(root, &["config", "log.showRoot", "false"]);
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join(".changeset/root.md"), "a long enough changeset body\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial import (#12)"]);
    run_git(root, &["switch", "-q", "-c", "feature"]);
    std::fs::write(root.join(".changeset/one.md"), "a long enough changeset body\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "add one"]);
    run_git(root, &["switch", "-q", "main"]);
    run_git(
        root,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge pull request #7 from o/feature",
            "feature",
        ],
    );
    run_git(root, &["mv", ".changeset/one.md", ".changeset/renamed.md"]);
    run_git(root, &["commit", "-q", "-m", "rename it (#2)"]);

    let git = GitAccess::new(root, &GitRunner);
    let found = changeset_pull_requests(&git, Path::new(".changeset")).unwrap();

    assert_eq!(found.get("renamed"), Some(&2));
    assert_eq!(found.get("one"), Some(&7));
    assert_eq!(found.get("root"), Some(&12));
}
