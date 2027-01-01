use super::*;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use callisto_model::{
    CommandError, CommandOutput, CommandRunner, DepEdge, ManifestDecl, ManifestFormat, ManifestRole, Package,
};

fn make_pkg(name: &str) -> Package {
    let manifest = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    Package {
        id: PackageId::parse(name).unwrap(),
        manifests: vec![manifest],
        changelog: None,
        release_trigger: callisto_model::ReleaseTrigger::Changeset,
        publish_to: Vec::new(),
        tag_template: None,
    }
}

struct FixedGraph {
    pkgs: Vec<Package>,
}

impl DependencyResolver for FixedGraph {
    fn packages(&self) -> impl Iterator<Item = &Package> {
        self.pkgs.iter()
    }

    fn dependencies_of(&self, _id: &PackageId) -> impl Iterator<Item = &DepEdge> {
        std::iter::empty()
    }

    fn dependents_of(&self, _id: &PackageId) -> impl Iterator<Item = &DepEdge> {
        std::iter::empty()
    }
}

/// A `CommandRunner` double that never touches a real `git` binary: it
/// answers `git for-each-ref` with a canned tag list and counts every
/// invocation, to count how many `git` spawns a `TagIndex::build` call
/// costs.
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

struct FakeGitTagRunner {
    calls: AtomicUsize,
    tags: Vec<String>,
}

impl FakeGitTagRunner {
    fn new(tags: Vec<String>) -> Self {
        FakeGitTagRunner {
            calls: AtomicUsize::new(0),
            tags,
        }
    }
}

impl CommandRunner for FakeGitTagRunner {
    fn run(&self, program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        assert_eq!(program, "git");
        // A probe of a tag's commit finds nothing, so no other owner is evident.
        if matches!(args.first(), Some(&"rev-parse" | &"grep")) {
            return Ok(CommandOutput {
                exit_code: Some(1),
                stdout: String::new(),
                stderr: String::new(),
            });
        }
        assert_eq!(args[0], "for-each-ref");
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: self
                .tags
                .iter()
                .map(|tag| format!("{tag}\0commit\0{COMMIT}\0\0"))
                .collect::<Vec<_>>()
                .join("\n"),
            stderr: String::new(),
        })
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        // No tag's commit holds a manifest, as the probes above find.
        if args.first() == Some(&"cat-file") {
            let stdout = String::from_utf8_lossy(stdin)
                .lines()
                .map(|object| format!("{object} missing\n"))
                .collect();
            return Ok(CommandOutput {
                exit_code: Some(0),
                stdout,
                stderr: String::new(),
            });
        }
        self.run(program, args, cwd)
    }
}

/// A directory outside any Git repository, so every `git` call is
/// answered by the test's runner.
fn non_repo_dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// Spec: `TagIndex::build` selects each package's last tag from the
/// `git for-each-ref` output.
#[test]
fn test_tag_index_build_selects_last_tag_from_git_tag_list() {
    let dir = non_repo_dir();
    let runner = FakeGitTagRunner::new(vec!["pkg-a@2.0.0".to_string()]);
    let graph = FixedGraph {
        pkgs: vec![make_pkg("pkg-a")],
    };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg)
        .expect("TagIndex::build must succeed from the git tag list");

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    assert_eq!(
        tags.last_tag(&pkg_id).map(|t| t.version.render().to_string()),
        Some("2.0.0".to_string())
    );
}

#[test]
fn a_tag_that_matches_the_template_but_is_not_a_version_is_reported_once() {
    let dir = non_repo_dir();
    let runner = FakeGitTagRunner::new(vec!["pkg-a@1.0.0".to_string(), "pkg-a@nightly".to_string()]);
    let mut sharing = vec![make_pkg("pkg-a"), make_pkg("pkg-b")];
    for pkg in &mut sharing {
        pkg.tag_template = Some(TagTemplate::parse("pkg-a@{version}").unwrap());
    }
    let graph = FixedGraph { pkgs: sharing };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    assert_eq!(tags.diagnostics.len(), 1, "{:?}", tags.diagnostics);
    assert_eq!(
        tags.diagnostics[0].code,
        callisto_model::DiagnosticCode::TagGlobNonVersionMatch
    );
    assert!(tags.diagnostics[0].message.contains("pkg-a@nightly"));
}

/// Spec: `TagIndex::build` must fetch the raw tag list exactly once per
/// build, not once per package -- each `CommandRunner` round-trip is a
/// subprocess spawn, so N packages must not cost N round-trips.
#[test]
fn test_tag_index_build_batches_tag_fetch_across_packages() {
    let dir = non_repo_dir();
    let runner = FakeGitTagRunner::new(vec![
        "pkg-a@1.0.0".to_string(),
        "pkg-b@1.0.0".to_string(),
        "pkg-c@1.0.0".to_string(),
    ]);
    let graph = FixedGraph {
        pkgs: vec![make_pkg("pkg-a"), make_pkg("pkg-b"), make_pkg("pkg-c")],
    };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    for name in ["pkg-a", "pkg-b", "pkg-c"] {
        let id = PackageId::parse(name).unwrap();
        assert!(tags.last_tag(&id).is_some(), "{name} should have a tag");
    }

    assert_eq!(
        runner.calls.load(Ordering::SeqCst),
        1,
        "TagIndex::build must fetch the tag list once for all 3 packages, not once per package"
    );
}

#[test]
fn candidates_are_the_tags_beginning_with_the_literal_prefix() {
    let all = vec![
        "pkg-a@1.0.0".to_string(),
        "pkg-ab@1.0.0".to_string(),
        "pkg-a@2.0.0-beta".to_string(),
        "other".to_string(),
    ];
    let tmpl = TagTemplate::parse("pkg-a@{version}").unwrap();
    assert_eq!(
        SortedTags::new(&all).candidates(&tmpl),
        ["pkg-a@1.0.0", "pkg-a@2.0.0-beta"]
    );
}

#[test]
fn test_tag_index_build_with_zero_tags_returns_none_for_every_package() {
    let dir = non_repo_dir();
    let runner = FakeGitTagRunner::new(vec![]);
    let graph = FixedGraph {
        pkgs: vec![make_pkg("pkg-a"), make_pkg("pkg-b")],
    };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    for name in ["pkg-a", "pkg-b"] {
        let id = PackageId::parse(name).unwrap();
        assert!(
            tags.last_tag(&id).is_none(),
            "{name} should have no last tag in a zero-tag repo"
        );
    }
}

/// Spec: `TagIndex::build` across multiple packages whose glob patterns
/// select from an overlapping/shared tag namespace must resolve each
/// package to its own highest-versioned tag, not cross-contaminate.
/// `pkg-a` and `pkg-ab` share the `pkg-a` prefix, so this also exercises
/// that `matching_tags`'s glob matching (not a naive `starts_with`)
/// keeps them apart.
#[test]
fn test_tag_index_build_multiple_packages_overlapping_tag_prefixes() {
    let dir = non_repo_dir();
    let runner = FakeGitTagRunner::new(vec![
        "pkg-a@1.0.0".to_string(),
        "pkg-a@1.5.0".to_string(),
        "pkg-ab@9.0.0".to_string(),
        "pkg-ab@9.1.0".to_string(),
    ]);
    let graph = FixedGraph {
        pkgs: vec![make_pkg("pkg-a"), make_pkg("pkg-ab")],
    };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    let pkg_a = PackageId::parse("pkg-a").unwrap();
    let pkg_ab = PackageId::parse("pkg-ab").unwrap();
    assert_eq!(
        tags.last_tag(&pkg_a).map(|t| t.version.render().to_string()),
        Some("1.5.0".to_string())
    );
    assert_eq!(
        tags.last_tag(&pkg_ab).map(|t| t.version.render().to_string()),
        Some("9.1.0".to_string())
    );
}

/// A `CommandRunner` double that always fails, standing in for a
/// missing `git` binary.
struct FailingRunner;

impl CommandRunner for FailingRunner {
    fn run(&self, _program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        Err(CommandError::NotFound {
            program: "git".to_string(),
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

/// Spec: `TagIndex::build` must use `pkg.tag_template` when it is set
/// instead of always defaulting to `{name}@{version}`. A package with
/// `tag_template: Some(TagTemplate::parse("v{version}"))` must resolve
/// tags like `"v1.2.3"`, and a package with `tag_template: None` must
/// still fall back to the default `{name}@{version}` pattern.
#[test]
fn tag_index_uses_custom_tag_template_when_set() {
    let dir = non_repo_dir();
    let runner = FakeGitTagRunner::new(vec!["v1.2.3".to_string(), "pkg-default@4.5.6".to_string()]);

    let manifest = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();

    let custom_pkg = Package {
        id: PackageId::parse("custom-pkg").unwrap(),
        manifests: vec![manifest.clone()],
        changelog: None,
        release_trigger: callisto_model::ReleaseTrigger::Changeset,
        publish_to: Vec::new(),
        tag_template: Some(TagTemplate::parse("v{version}").unwrap()),
    };
    let default_pkg = Package {
        id: PackageId::parse("pkg-default").unwrap(),
        manifests: vec![manifest],
        changelog: None,
        release_trigger: callisto_model::ReleaseTrigger::Changeset,
        publish_to: Vec::new(),
        tag_template: None,
    };

    let graph = FixedGraph {
        pkgs: vec![custom_pkg, default_pkg],
    };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).expect("TagIndex::build must succeed");

    let custom_id = PackageId::parse("custom-pkg").unwrap();
    let default_id = PackageId::parse("pkg-default").unwrap();

    assert_eq!(
        tags.last_tag(&custom_id).map(|t| t.version.render().to_string()),
        Some("1.2.3".to_string()),
        "package with custom tag_template 'v{{version}}' must resolve 'v1.2.3'"
    );
    assert_eq!(
        tags.last_tag(&default_id).map(|t| t.version.render().to_string()),
        Some("4.5.6".to_string()),
        "package with no tag_template must fall back to 'pkg-default@{{version}}'"
    );
}

/// Spec: for a package with no explicit `tag_template`, `TagIndex::build`
/// must resolve the same default template `TagTemplate::default_for`
/// would produce -- `release.rs`'s existing tag-name construction already
/// calls `default_for` directly via
/// `unwrap_or_else(|| callisto_model::TagTemplate::default_for(&package.id))`,
/// and `TagIndex::build`'s own default must agree with it byte-for-byte
/// rather than re-deriving the same value through a separate
/// `TagTemplate::parse(&format!(...))` call that could diverge (e.g. by
/// additionally rejecting a package name `default_for` would silently
/// accept).
#[test]
fn tag_index_default_template_matches_tag_template_default_for() {
    let dir = non_repo_dir();
    let runner = FakeGitTagRunner::new(vec![]);
    let graph = FixedGraph {
        pkgs: vec![make_pkg("pkg-a")],
    };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).expect("TagIndex::build must succeed");

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    assert_eq!(
        tags.template(&pkg_id),
        &TagTemplate::default_for(&pkg_id),
        "TagIndex::build's default template must match TagTemplate::default_for exactly"
    );
}

/// Spec: when the `CommandRunner` returns `Err`, `TagIndex::build` must
/// propagate that error up
/// through the whole build rather than panicking or silently swallowing
/// it into an empty tag list per-package.
#[test]
fn test_tag_index_build_propagates_command_runner_error() {
    let dir = non_repo_dir();
    let runner = FailingRunner;
    let graph = FixedGraph {
        pkgs: vec![make_pkg("pkg-a")],
    };
    let cfg = crate::config::load(dir.path()).unwrap();
    let git = GitAccess::new(dir.path(), &runner);

    let is_command_err = matches!(
        TagIndex::build(&git, &graph, &Default::default(), &cfg),
        Err(GraphError::Vcs(callisto_model::vcs::VcsError::Command(_)))
    );

    assert!(
        is_command_err,
        "TagIndex::build must propagate the CommandRunner error as GraphError::Command"
    );
}

/// Every tag of a commit that held the name in another ecosystem is rejected, not only the newest.
#[test]
fn all_tags_made_on_one_commit_by_another_package_are_foreign() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    let run = |args: &[&str]| {
        let output = callisto_fixtures::git::git_command()
            .args(args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}");
    };
    std::fs::create_dir_all(root.join("crates/foo")).unwrap();
    std::fs::write(
        root.join("crates/foo/Cargo.toml"),
        "[package]\nname = \"foo\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "cargo foo"]);
    for version in ["1.0.0", "1.0.1", "1.0.2"] {
        run(&[
            "-c",
            "tag.gpgSign=false",
            "tag",
            "-a",
            "-m",
            "release",
            &format!("foo@{version}"),
        ]);
    }
    run(&["rm", "-rq", "crates"]);
    std::fs::create_dir_all(root.join("packages/foo")).unwrap();
    std::fs::write(
        root.join("packages/foo/package.json"),
        r#"{"name":"foo","version":"1.0.0"}"#,
    )
    .unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "npm foo"]);

    let locator = crate::locate::IgnoreWalkLocator::new(root);
    let ws = crate::Workspace::load(root.to_path_buf(), &locator, &callisto_fixtures::git::GitRunner).expect("load");
    let pkg = ws.graph.packages().next().expect("one package").id.clone();
    let index = ws.tags().expect("tags");
    assert!(index.last_tag(&pkg).is_none(), "{:?}", index.last_tag(&pkg));
    for version in ["1.0.0", "1.0.1", "1.0.2"] {
        assert!(!index.is_tag_of(&pkg, &format!("foo@{version}")), "foo@{version}");
    }
}

#[test]
fn record_skipped_deduplicates_identical_messages_across_calls() {
    let diag = |msg: &str| Diagnostic {
        code: DiagnosticCode::TagOwnedByAnotherPackage,
        severity: DiagnosticSeverity::Warning,
        message: msg.to_string(),
        package: None,
        path: None,
        error_under_strict: false,
        governed_by: None,
    };
    let mut seen = std::collections::HashSet::new();
    let mut diagnostics = Vec::new();
    record_skipped(vec![diag("a"), diag("b"), diag("a")], &mut seen, &mut diagnostics);
    record_skipped(vec![diag("b"), diag("c")], &mut seen, &mut diagnostics);
    let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(messages, ["a", "b", "c"]);
}
