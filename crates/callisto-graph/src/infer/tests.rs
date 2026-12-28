use std::path::{Path, PathBuf};

use callisto_fixtures::git::{git_command, init_repo, run_git, GitRunner};
use callisto_model::vcs::GitAccess;
use callisto_model::{Version, VersionGrammar};

use super::*;

fn commit_file(repo: &Path, path: &str, message: &str) {
    let file = repo.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, message).unwrap();
    run_git(repo, &["add", "-A"]);
    run_git(repo, &["commit", "-q", "-m", message]);
}

fn native_log(root: &Path, format: &str, pathspecs: &[PathBuf]) -> Vec<String> {
    let mut args = vec!["log".to_owned(), "--no-merges".to_owned(), "--full-history".to_owned()];
    args.push(format!("--format={format}"));
    args.push("--".to_owned());
    args.extend(pathspecs.iter().map(|p| format!(":(literal){}", p.display())));
    let output = git_command().args(&args).current_dir(root).output().unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// One walk answers every package as if each were asked alone: a path selects itself and what is below it, never a
/// sibling sharing its prefix, whatever the repository's diff config or where the workspace sits in it.
#[test]
fn shared_walk_attributes_each_commit_as_native_git_log_does() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    run_git(repo, &["config", "log.showRoot", "false"]);
    run_git(repo, &["config", "diff.renames", "copies"]);
    run_git(repo, &["config", "diff.relative", "false"]);
    commit_file(repo, "ws/a/x", "feat: a");
    commit_file(repo, "outside.txt", "chore: outside");
    commit_file(repo, "ws/ab/x", "fix: ab");
    run_git(repo, &["mv", "ws/a/x", "ws/ab/y"]);
    run_git(repo, &["commit", "-q", "-m", "refactor: move a into ab"]);
    commit_file(repo, "ws/a/n/y", "fix: nested");
    run_git(repo, &["commit", "-q", "--allow-empty", "-m", "chore: empty"]);
    let root = repo.join("ws");

    let window = |pathspecs: &[&str]| InferenceWindowSpec {
        pathspecs: pathspecs.iter().map(PathBuf::from).collect(),
        since: None,
        current_version: Version::parse("1.0.0", VersionGrammar::SemVer).unwrap(),
        has_prior_release: true,
        policy: PreMajorInferencePolicy::Off,
    };
    let filtered = [window(&["a"]), window(&["ab"]), window(&["."])];
    let unfiltered = [window(&["a"]), window(&[])];
    let git = GitAccess::new(&root, &GitRunner);

    for windows in [&filtered[..], &unfiltered[..]] {
        let outcomes = CommitInference.infer(&git, windows).unwrap();
        for (window, outcome) in windows.iter().zip(outcomes) {
            let shas: Vec<String> = outcome
                .map(|o| o.commits.into_iter().map(|(sha, _)| sha.as_str().to_owned()).collect())
                .unwrap_or_default();
            assert_eq!(
                shas,
                native_log(&root, "%H", &window.pathspecs),
                "{:?}",
                window.pathspecs
            );
        }
    }
    assert_eq!(
        native_log(&root, "%s", &[PathBuf::from("a")]),
        ["fix: nested", "refactor: move a into ab", "feat: a"]
    );
    assert_eq!(
        native_log(&root, "%s", &[PathBuf::from("ab")]),
        ["refactor: move a into ab", "fix: ab"]
    );
    assert_eq!(native_log(&root, "%s", &[]).len(), 6);
}

#[test]
fn multi_bound_inference_parses_shared_commits_once_and_matches_per_bound_history() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    init_repo(repo);
    commit_file(repo, "a/f", "feat: a1");
    let sha_a = GitAccess::new(repo, &GitRunner)
        .resolve_commit("HEAD")
        .unwrap()
        .unwrap();
    commit_file(repo, "b/f", "fix: b1");
    let sha_b = GitAccess::new(repo, &GitRunner)
        .resolve_commit("HEAD")
        .unwrap()
        .unwrap();
    commit_file(repo, "a/f", "fix: a2");
    commit_file(repo, "b/f", "feat: b2");
    commit_file(repo, "c/f", "fix: c1");

    let window = |path: &str, since: Option<CommitSha>| InferenceWindowSpec {
        pathspecs: vec![PathBuf::from(path)],
        since,
        current_version: Version::parse("1.0.0", VersionGrammar::SemVer).unwrap(),
        has_prior_release: true,
        policy: PreMajorInferencePolicy::Off,
    };
    let windows = [window("a", Some(sha_a)), window("b", Some(sha_b)), window("c", None)];
    let git = GitAccess::new(repo, &GitRunner);
    let outcomes = CommitInference.infer(&git, &windows).unwrap();

    let a_out = outcomes[0].as_ref().unwrap();
    assert_eq!(a_out.severity, Severity::Patch);
    assert_eq!(a_out.commit_count, 1);
    assert_eq!(a_out.commits[0].1, "a2");

    let b_out = outcomes[1].as_ref().unwrap();
    assert_eq!(b_out.severity, Severity::Minor);
    assert_eq!(b_out.commit_count, 1);
    assert_eq!(b_out.commits[0].1, "b2");

    let c_out = outcomes[2].as_ref().unwrap();
    assert_eq!(c_out.severity, Severity::Patch);
    assert_eq!(c_out.commit_count, 1);
    assert_eq!(c_out.commits[0].1, "c1");
}
