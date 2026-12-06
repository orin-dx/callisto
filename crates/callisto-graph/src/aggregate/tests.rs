use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use callisto_model::NativeName;
use callisto_model::{
    CommandError, CommandOutput, CommandRunner, DepEdge, Ecosystem, GroupKind, GroupName, ManifestDecl, ManifestFormat,
    ManifestRole, Package,
};

use crate::config::{GroupDef, GroupMember};
use crate::infer::{InferenceOutcome, InferenceWindowSpec, SeverityInference};
use callisto_fixtures::git::{init_repo, run_git};

/// Direct unit coverage for `apply_pre_major` across all three policy
/// states. `Off` never downgrades; `Conservative` downgrades
/// Major->Minor only; `ConservativeFeat` downgrades both Major->Minor
/// and Minor->Patch.
#[test]
fn apply_pre_major_off_never_downgrades() {
    let v = Version::semver(0, 1, 0);
    assert_eq!(
        apply_pre_major(Severity::Major, PreMajorInferencePolicy::Off, &v, true),
        (Severity::Major, false)
    );
    assert_eq!(
        apply_pre_major(Severity::Minor, PreMajorInferencePolicy::Off, &v, true),
        (Severity::Minor, false)
    );
}

#[test]
fn apply_pre_major_conservative_downgrades_major_to_minor_only() {
    let v = Version::semver(0, 1, 0);
    assert_eq!(
        apply_pre_major(Severity::Major, PreMajorInferencePolicy::Conservative, &v, true),
        (Severity::Minor, true)
    );
    assert_eq!(
        apply_pre_major(Severity::Minor, PreMajorInferencePolicy::Conservative, &v, true),
        (Severity::Minor, false),
        "Conservative must not also downgrade Minor->Patch"
    );
}

#[test]
fn apply_pre_major_conservative_feat_downgrades_both_levels() {
    let v = Version::semver(0, 1, 0);
    assert_eq!(
        apply_pre_major(Severity::Major, PreMajorInferencePolicy::ConservativeFeat, &v, true),
        (Severity::Minor, true)
    );
    assert_eq!(
        apply_pre_major(Severity::Minor, PreMajorInferencePolicy::ConservativeFeat, &v, true),
        (Severity::Patch, true)
    );
}

/// Shells out to the real `git` binary.
struct RealGitRunner;

impl CommandRunner for RealGitRunner {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        let output = callisto_fixtures::git::fixture_command(program)
            .args(args)
            .current_dir(cwd)
            .output()
            .map_err(|e| CommandError::Io {
                program: program.to_string(),
                message: e.to_string(),
            })?;
        Ok(CommandOutput {
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        callisto_fixtures::git::GitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

/// A `CommandRunner` double that answers `git rev-parse --verify --quiet
/// <tag>^{commit}` with a canned SHA and counts invocations.
struct FakeRevParseRunner {
    calls: AtomicUsize,
    tag: String,
    sha: CommitSha,
}

impl CommandRunner for FakeRevParseRunner {
    fn run(&self, program: &str, args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        assert_eq!(program, "git");
        assert_eq!(
            args,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                format!("refs/tags/{}^{{commit}}", self.tag).as_str()
            ]
        );
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: format!("{}\n", self.sha.as_str()),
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

/// Spec: `load_changesets` must include the filename in its error when a changeset file
/// fails `parse_changeset`. A bare `?` would yield a
/// `GraphError::Format(ParseError)` with no path, so the failing file could not be triaged.
#[test]
fn test_load_changesets_error_includes_filename() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();

    // Missing `---` frontmatter delimiter — parse_changeset returns
    // ParseError::MissingFrontmatterStart. The error must carry the filename so the
    // developer can find the broken file.
    std::fs::write(cs_dir.join("malformed-changeset.md"), "cargo/foo: patch\n\nSummary.\n").unwrap();

    let cfg = crate::config::load(root).unwrap();
    let result = load_changesets(root, &cfg);

    let err = result.expect_err("load_changesets must return Err for a malformed changeset file");
    let err_display = format!("{err}");
    assert!(
        err_display.contains("malformed-changeset"),
        "error message must contain the offending filename so the developer can triage; \
             got: {err_display:?}"
    );
}

/// Spec: `resolve_since` resolves the tag with one `git rev-parse
/// --verify --quiet <tag>^{commit}`.
#[test]
fn test_resolve_since_resolves_the_tag_through_git() {
    let dir = tempfile::tempdir().unwrap();
    let sha = CommitSha::parse("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef").unwrap();
    let runner = FakeRevParseRunner {
        calls: AtomicUsize::new(0),
        tag: "pkg-a@1.0.0".to_string(),
        sha: sha.clone(),
    };
    let git = GitAccess::new(dir.path(), &runner);

    let resolved = resolve_since(&git, &TagIndex::empty(), "pkg-a@1.0.0").unwrap();

    assert_eq!(resolved, sha);
    assert_eq!(runner.calls.load(Ordering::SeqCst), 1);
}

/// An `IdentityIndex` reflecting `pkg`'s own canonical manifests, as
/// `ManifestWalkResolver::build` would populate it for a real workspace --
/// `resolve_target_package` resolves through this, not through `pkg.id`
/// directly, so every `aggregate()` test needs one to resolve its
/// changeset entries at all.
fn identity_for(pkg: &Package) -> IdentityIndex {
    identity_for_all(std::iter::once(pkg))
}

/// [`identity_for`] over several packages at once, for the
/// `resolve_target_package` cross-ecosystem-ambiguity tests below.
fn identity_for_all<'a>(packages: impl IntoIterator<Item = &'a Package>) -> IdentityIndex {
    let mut index = IdentityIndex::default();
    for pkg in packages {
        for manifest in pkg.canonical_manifests() {
            index
                .native
                .insert(NativeName::new(manifest.ecosystem(), pkg.id.name()), pkg.id.clone());
        }
    }
    index
}

struct SinglePackageGraph {
    pkg: Package,
}

impl DependencyResolver for SinglePackageGraph {
    fn packages(&self) -> impl Iterator<Item = &Package> {
        std::iter::once(&self.pkg)
    }

    fn dependencies_of(&self, _id: &PackageId) -> impl Iterator<Item = &DepEdge> {
        std::iter::empty()
    }

    fn dependents_of(&self, _id: &PackageId) -> impl Iterator<Item = &DepEdge> {
        std::iter::empty()
    }
}

struct TwoPackageGraph {
    packages: Vec<Package>,
}

impl DependencyResolver for TwoPackageGraph {
    fn packages(&self) -> impl Iterator<Item = &Package> {
        self.packages.iter()
    }

    fn dependencies_of(&self, _id: &PackageId) -> impl Iterator<Item = &DepEdge> {
        std::iter::empty()
    }

    fn dependents_of(&self, _id: &PackageId) -> impl Iterator<Item = &DepEdge> {
        std::iter::empty()
    }
}

/// Records the `since` value passed into `InferenceWindowSpec` without
/// doing any real inference work.
#[derive(Default)]
struct RecordingInference {
    captured_since: Mutex<Option<CommitSha>>,
}

impl SeverityInference for RecordingInference {
    fn infer(
        &self,
        _git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        *self.captured_since.lock().unwrap() = windows[0].since.clone();
        Ok(vec![None; windows.len()])
    }
}

/// Spec: `aggregate()` must scope commit inference to `last_tag..HEAD`
/// instead of walking full history on every run. Reproduces the bug by
/// building a real one-package repo with a real release tag, then
/// asserting the `since` field handed to `SeverityInference::infer`
/// carries the commit SHA the tag points at (not `None`, which forces a
/// full-history walk in `crate::conventional::window::fetch_commits`).
#[test]
fn test_aggregate_scopes_inference_window_to_last_tag() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let tag_name = format!("{}@1.0.0", pkg_id.display_name());
    // Explicit message + disabled gpg signing so this is robust
    // regardless of the developer machine's global git config (e.g.
    // `tag.forceSignAnnotated` / `tag.gpgSign`).
    run_git(root, &["-c", "tag.gpgSign=false", "tag", "-m", "release", &tag_name]);

    // A commit after the tag must stay outside a window scoped to `tag_name`; a `since: None` window would reach it.
    std::fs::write(root.join("CHANGES.md"), "more\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "feat: add changes file"]);

    let expected_sha_output = callisto_fixtures::git::git_command()
        .args(["rev-parse", "--verify", "--quiet", &format!("{tag_name}^{{commit}}")])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(expected_sha_output.status.success());
    let expected_sha = CommitSha::parse(String::from_utf8_lossy(&expected_sha_output.stdout).trim()).unwrap();

    let runner = RealGitRunner;
    let manifest = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let graph = SinglePackageGraph {
        pkg: Package {
            id: pkg_id.clone(),
            manifests: vec![manifest],
            changelog: None,
            release_trigger: callisto_model::ReleaseTrigger::Auto,
            publish_to: Vec::new(),
            tag_template: None,
        },
    };
    let git = GitAccess::new(root, &runner);
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    // Sanity: the tag we just created was actually picked up.
    assert_eq!(
        tags.last_tag(&pkg_id).map(|t| t.version.render().to_string()),
        Some("1.0.0".to_string())
    );

    let inference = RecordingInference::default();
    let base_versions = BTreeMap::new();

    aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    let captured = inference.captured_since.lock().unwrap().clone();
    assert_eq!(
        captured,
        Some(expected_sha),
        "aggregate() must scope inference to last_tag..HEAD instead of hardcoding `since: None` \
             (full history)"
    );
}

/// Records the `pathspecs` value passed into `InferenceWindowSpec`
/// without doing any real inference work.
#[derive(Default)]
struct RecordingPathspecsInference {
    captured_pathspecs: Mutex<Vec<PathBuf>>,
}

impl SeverityInference for RecordingPathspecsInference {
    fn infer(
        &self,
        _git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        *self.captured_pathspecs.lock().unwrap() = windows[0].pathspecs.clone();
        Ok(vec![None; windows.len()])
    }
}

/// Spec: `aggregate()` must scope commit inference to the package's
/// source *directory*, not the manifest *file* path -- otherwise
/// inference only ever matches commits touching the manifest itself,
/// never real source changes, making it a near-total no-op. Reproduces
/// the bug directly: a package whose canonical manifest lives at
/// `crates/pkg-a/Cargo.toml` must produce a pathspec of `crates/pkg-a`
/// (mirroring `changed::package_paths`'s directory-scoping convention),
/// not `crates/pkg-a/Cargo.toml`.
#[test]
fn test_aggregate_scopes_inference_pathspecs_to_package_directory() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let manifest = ManifestDecl::new(
        "crates/pkg-a/Cargo.toml",
        ManifestRole::Canonical,
        ManifestFormat::CargoToml,
    )
    .unwrap();
    let graph = SinglePackageGraph {
        pkg: Package {
            id: pkg_id.clone(),
            manifests: vec![manifest],
            changelog: None,
            release_trigger: callisto_model::ReleaseTrigger::Auto,
            publish_to: Vec::new(),
            tag_template: None,
        },
    };

    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    let inference = RecordingPathspecsInference::default();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id, Version::semver(0, 1, 0));

    aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    let captured = inference.captured_pathspecs.lock().unwrap().clone();
    assert_eq!(
        captured,
        vec![PathBuf::from("crates/pkg-a")],
        "aggregate() must scope inference pathspecs to the package's source directory, not the \
             manifest file path"
    );
}

struct FixedCommitsInference {
    commits: Vec<(CommitSha, String)>,
}

impl SeverityInference for FixedCommitsInference {
    fn infer(
        &self,
        _git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        let outcome = InferenceOutcome {
            severity: Severity::Minor,
            commit_count: self.commits.len(),
            remapped: false,
            commits: self.commits.clone(),
        };
        Ok(vec![Some(outcome); windows.len()])
    }
}

/// aggregate() must retain InferenceOutcome.commits
/// on Aggregation.inference_commits keyed by package, not discard it
/// after constructing BumpReason::Inference (which only carries a count).
#[test]
fn test_aggregate_retains_inference_commits_on_aggregation() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let manifest = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let graph = SinglePackageGraph {
        pkg: Package {
            id: pkg_id.clone(),
            manifests: vec![manifest],
            changelog: None,
            release_trigger: callisto_model::ReleaseTrigger::Auto,
            publish_to: Vec::new(),
            tag_template: None,
        },
    };
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), callisto_model::Version::semver(1, 0, 0));

    let sha_recent = CommitSha::parse(&"a".repeat(40)).unwrap();
    let inference = FixedCommitsInference {
        commits: vec![(sha_recent.clone(), "feat: recent".to_string())],
    };

    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    assert_eq!(
        agg.inference_commits.get(&pkg_id),
        Some(&vec![(sha_recent, "feat: recent".to_string())]),
        "Aggregation.inference_commits must retain InferenceOutcome.commits for the package"
    );
}

/// Records how many times `infer()` was called, without doing any real
/// inference work.
#[derive(Default)]
struct CountingInference {
    calls: AtomicUsize,
}

impl SeverityInference for CountingInference {
    fn infer(
        &self,
        _git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(vec![None; windows.len()])
    }
}

/// A package resolved to `ReleaseTrigger::Changeset` (the default) must not
/// have commit-based severity inference invoked at all, even when the `inference`
/// feature is compiled in -- its severity comes only from pending changesets.
#[test]
fn test_aggregate_skips_inference_for_changeset_trigger() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let manifest = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let graph = SinglePackageGraph {
        pkg: Package {
            id: pkg_id.clone(),
            manifests: vec![manifest],
            changelog: None,
            release_trigger: callisto_model::ReleaseTrigger::Changeset,
            publish_to: Vec::new(),
            tag_template: None,
        },
    };
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id, callisto_model::Version::semver(1, 0, 0));

    let inference = CountingInference::default();
    aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    assert_eq!(
        inference.calls.load(Ordering::SeqCst),
        0,
        "aggregate() must not invoke SeverityInference::infer for a package whose \
             resolved release_trigger is ReleaseTrigger::Changeset"
    );
}

/// A package resolved to `ReleaseTrigger::Auto` must still run commit-based
/// severity inference, and its outcome can still raise the package's severity above
/// what pending changesets alone would produce -- unchanged from current behavior.
#[test]
fn test_aggregate_runs_inference_for_auto_trigger_and_raises_severity() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let manifest = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let graph = SinglePackageGraph {
        pkg: Package {
            id: pkg_id.clone(),
            manifests: vec![manifest],
            changelog: None,
            release_trigger: callisto_model::ReleaseTrigger::Auto,
            publish_to: Vec::new(),
            tag_template: None,
        },
    };
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), callisto_model::Version::semver(1, 0, 0));

    // No changesets on disk: with no other signal, severity stays `None`
    // unless inference itself raises it.
    let inference = FixedCommitsInference {
        commits: vec![(CommitSha::parse(&"b".repeat(40)).unwrap(), "feat: auto".to_string())],
    };

    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    assert_eq!(
        agg.severities().get(&pkg_id),
        Some(&Severity::Minor),
        "aggregate() must invoke inference for ReleaseTrigger::Auto and let its outcome \
             raise the package's severity"
    );
}

/// Spec: `aggregate()` scopes inference to the commit the last tag
/// points at.
#[test]
fn test_aggregate_resolves_since_to_the_tag_commit() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let tag_name = format!("{}@1.0.0", pkg_id.display_name());
    run_git(root, &["-c", "tag.gpgSign=false", "tag", "-m", "release", &tag_name]);

    std::fs::write(root.join("CHANGES.md"), "more\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "feat: add changes file"]);

    let expected_sha_output = callisto_fixtures::git::git_command()
        .args(["rev-parse", "--verify", "--quiet", &format!("{tag_name}^{{commit}}")])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(expected_sha_output.status.success());
    let expected_sha = CommitSha::parse(String::from_utf8_lossy(&expected_sha_output.stdout).trim()).unwrap();

    let runner = RealGitRunner;
    let manifest = ManifestDecl::new("Cargo.toml", ManifestRole::Canonical, ManifestFormat::CargoToml).unwrap();
    let graph = SinglePackageGraph {
        pkg: Package {
            id: pkg_id.clone(),
            manifests: vec![manifest],
            changelog: None,
            release_trigger: callisto_model::ReleaseTrigger::Auto,
            publish_to: Vec::new(),
            tag_template: None,
        },
    };
    let git = GitAccess::new(root, &runner);
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    assert_eq!(
        tags.last_tag(&pkg_id).map(|t| t.version.render().to_string()),
        Some("1.0.0".to_string())
    );

    let inference = RecordingInference::default();
    let base_versions = BTreeMap::new();

    aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    let captured = inference.captured_since.lock().unwrap().clone();
    assert_eq!(
        captured,
        Some(expected_sha),
        "aggregate() must resolve `since` to the last tag's commit"
    );
}

// Auto so `aggregate()` runs inference; the manifest format must match `id`'s ecosystem or native-name identity registers the wrong one.
fn make_pkg(id: PackageId) -> Package {
    let (filename, format) = match id.ecosystem() {
        Some(Ecosystem::Npm) => ("package.json", ManifestFormat::PackageJson),
        Some(Ecosystem::Pypi) => ("pyproject.toml", ManifestFormat::PyprojectToml),
        _ => ("Cargo.toml", ManifestFormat::CargoToml),
    };
    let manifest = ManifestDecl::new(filename, ManifestRole::Canonical, format).unwrap();
    Package {
        id,
        manifests: vec![manifest],
        changelog: None,
        release_trigger: callisto_model::ReleaseTrigger::Auto,
        publish_to: Vec::new(),
        tag_template: None,
    }
}

/// Spec: a changeset entry naming a package by its bare name (no
/// ecosystem prefix) must NOT silently resolve against an arbitrary
/// candidate when the graph contains packages in two or more ecosystems
/// sharing that name. Resolving `foo` against both `cargo/foo` and
/// `npm/foo` is genuinely ambiguous and must be a caller-visible error,
/// not a first-match-wins pick based on iteration order.
#[test]
fn test_resolve_target_package_ambiguous_bare_name_errors() {
    let pkg_cargo = make_pkg(PackageId::parse("cargo/foo").unwrap());
    let pkg_npm = make_pkg(PackageId::parse("npm/foo").unwrap());
    let packages = [pkg_cargo, pkg_npm];
    let identity = identity_for_all(&packages);
    let bare = PackageId::parse("foo").unwrap();

    let result = resolve_target_package(packages.iter(), &identity, &bare);

    match result {
        Err(GraphError::AmbiguousName { name, candidates }) => {
            assert_eq!(name, "foo");
            assert_eq!(candidates.len(), 2);
            assert!(candidates.contains(&PackageId::parse("cargo/foo").unwrap()));
            assert!(candidates.contains(&PackageId::parse("npm/foo").unwrap()));
        }
        other => panic!("expected GraphError::AmbiguousName, got {other:?}"),
    }
}

/// Spec: a bare-name lookup must still resolve fine when the name is
/// unambiguous (only one package with that name across all ecosystems
/// in the graph).
#[test]
fn test_resolve_target_package_unambiguous_bare_name_resolves() {
    let pkg_cargo = make_pkg(PackageId::parse("cargo/foo").unwrap());
    let pkg_other = make_pkg(PackageId::parse("cargo/bar").unwrap());
    let packages = [pkg_cargo, pkg_other];
    let identity = identity_for_all(&packages);
    let bare = PackageId::parse("foo").unwrap();

    let result = resolve_target_package(packages.iter(), &identity, &bare).unwrap();

    assert_eq!(
        result.map(|p| p.id.clone()),
        Some(PackageId::parse("cargo/foo").unwrap())
    );
}

/// Spec: a bare-name lookup for a name that doesn't exist anywhere in
/// the graph resolves to `None` (not an error) -- unknown-package
/// reporting is the caller's responsibility (see validate.rs).
#[test]
fn test_resolve_target_package_unknown_name_returns_none() {
    let pkg_cargo = make_pkg(PackageId::parse("cargo/foo").unwrap());
    let packages = [pkg_cargo];
    let identity = identity_for_all(&packages);
    let bare = PackageId::parse("does-not-exist").unwrap();

    let result = resolve_target_package(packages.iter(), &identity, &bare).unwrap();

    assert!(result.is_none());
}

/// Spec: the ambiguity check must not assume exactly two colliding
/// candidates. A workspace with the same bare name registered in three
/// or more ecosystems (cargo/foo, npm/foo, pypi/foo) must still report
/// every candidate in `AmbiguousName`, not just the first two (an
/// off-by-one truncation or a hardcoded pairwise assumption would not
/// be caught by the two-ecosystem test above).
#[test]
fn test_resolve_target_package_ambiguous_bare_name_three_ecosystems_errors() {
    let pkg_cargo = make_pkg(PackageId::parse("cargo/foo").unwrap());
    let pkg_npm = make_pkg(PackageId::parse("npm/foo").unwrap());
    let pkg_pypi = make_pkg(PackageId::parse("pypi/foo").unwrap());
    let packages = [pkg_cargo, pkg_npm, pkg_pypi];
    let identity = identity_for_all(&packages);
    let bare = PackageId::parse("foo").unwrap();

    let result = resolve_target_package(packages.iter(), &identity, &bare);

    match result {
        Err(GraphError::AmbiguousName { name, candidates }) => {
            assert_eq!(name, "foo");
            assert_eq!(candidates.len(), 3);
            assert!(candidates.contains(&PackageId::parse("cargo/foo").unwrap()));
            assert!(candidates.contains(&PackageId::parse("npm/foo").unwrap()));
            assert!(candidates.contains(&PackageId::parse("pypi/foo").unwrap()));
        }
        other => panic!("expected GraphError::AmbiguousName with 3 candidates, got {other:?}"),
    }
}

/// A bare selector is a plain spelling match; only qualified selectors apply registry equivalence.
#[test]
fn test_resolve_target_package_bare_name_matching_is_case_sensitive() {
    let pkg_cargo = make_pkg(PackageId::parse("cargo/Foo").unwrap());
    let packages = [pkg_cargo];
    let identity = identity_for_all(&packages);
    let bare = PackageId::parse("foo").unwrap();

    let result = resolve_target_package(packages.iter(), &identity, &bare).unwrap();

    assert!(result.is_none());
}

/// Spec: a changeset where EVERY entry references a package not in the
/// workspace must NOT be added to `consumed` (which would silently delete
/// it on disk) and must emit a `DiagnosticCode::UnknownPackage` warning
/// for each orphaned entry.  On the current (unfixed) code, the changeset
/// IS added to `consumed` before the entry loop, so it ends up deleted
/// despite no version bump ever being recorded.
#[test]
fn test_orphaned_changeset_not_consumed_emits_unknown_package_diagnostic() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    // Minimal git repo so TagIndex::build can enumerate tags.
    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    // Changeset referencing only pkg-foo which is NOT in the workspace.
    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    std::fs::write(
        cs_dir.join("orphan-cs.md"),
        "---\n\"pkg-foo\": minor\n---\n\nOrphaned changeset.\n",
    )
    .unwrap();

    // Workspace has only pkg-bar.
    let pkg_bar_id = PackageId::parse("pkg-bar").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_bar_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_bar_id.clone(), Version::semver(1, 0, 0));

    let inference = RecordingInference::default();
    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    assert!(
        agg.consumed.is_empty(),
        "a fully-orphaned changeset (all entries reference non-existent packages) must NOT \
             be added to consumed (which would cause it to be deleted on disk): got {:?}",
        agg.consumed
    );

    let unknown_pkg_diags: Vec<_> = agg
        .diagnostics
        .iter()
        .filter(|d| d.code == callisto_model::DiagnosticCode::UnknownPackage)
        .collect();
    assert!(
        !unknown_pkg_diags.is_empty(),
        "must emit at least one UnknownPackage diagnostic for orphaned changeset entries; \
             got diagnostics: {:?}",
        agg.diagnostics
    );
}

/// Spec: a changeset with a MIX of a known and an unknown package entry
/// is ignored in full. It is not consumed (that would delete the file and
/// lose the unknown entry's bump) and it does not bump the known package
/// either: it stays on disk, so applying it would bump that package again
/// on every run.
#[test]
fn test_changeset_with_one_unknown_entry_not_consumed() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    // One entry names a real workspace package, the other names a package
    // that has since been removed from the workspace.
    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    std::fs::write(
        cs_dir.join("mixed-cs.md"),
        "---\n\"pkg-bar\": patch\n\"pkg-removed\": minor\n---\n\nMixed changeset.\n",
    )
    .unwrap();

    let pkg_bar_id = PackageId::parse("pkg-bar").unwrap();
    let pkg_bar = make_pkg(pkg_bar_id.clone());
    let graph = TwoPackageGraph {
        packages: vec![pkg_bar.clone()],
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_bar_id.clone(), Version::semver(1, 0, 0));

    let inference = RecordingInference::default();
    let agg = aggregate(
        &graph,
        &identity_for(&pkg_bar),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &inference,
    )
    .unwrap();

    assert!(
        agg.consumed.is_empty(),
        "a changeset with any unresolved entry must NOT be added to consumed (which would \
             delete it on disk and permanently lose the unresolved entry's bump): got {:?}",
        agg.consumed
    );

    // The known entry must not bump: the changeset stays on disk, so applying it would bump the package again
    // on every run until the unknown entry is fixed.
    assert_eq!(agg.severities().get(&pkg_bar_id).copied(), None);
    assert!(agg.changelog_inputs.is_empty(), "{:?}", agg.changelog_inputs);

    let unknown_pkg_diags: Vec<_> = agg
        .diagnostics
        .iter()
        .filter(|d| d.code == callisto_model::DiagnosticCode::UnknownPackage)
        .collect();
    assert!(
        !unknown_pkg_diags.is_empty(),
        "must emit an UnknownPackage diagnostic for the unresolved entry; got diagnostics: {:?}",
        agg.diagnostics
    );
}

/// Spec: when a fixed group in callisto.toml references a package that
/// is absent from the workspace, `union_fixed` must NOT insert
/// the stale member into `agg.severities`. Doing so causes
/// `bump_target` in `solve_cascade` to call
/// `input.base.get(stale_id)` -> `None` ->
/// `Err(GraphError::Manifest(MissingField))`, crashing `callisto
/// version` with a misleading error. The stale member must be skipped
/// and an `UnknownPackage` warning emitted.
///
/// Setup: `pkg_bar` has `Severity::Minor` (from a changeset), `pkg_baz`
/// has none yet. Fixed group has all three: `pkg_foo` (stale),
/// `pkg_bar`, `pkg_baz`. `union_fixed` should propagate `Minor` to
/// `pkg_baz`, skip `pkg_foo` with a diagnostic, and
/// return `true` because `pkg_baz` changed.
#[test]
fn test_union_fixed_stale_member_emits_diagnostic_and_is_skipped() {
    let pkg_foo = PackageId::parse("pkg-foo").unwrap(); // stale: removed from workspace
    let pkg_bar = PackageId::parse("pkg-bar").unwrap(); // real workspace package (has severity)
    let pkg_baz = PackageId::parse("pkg-baz").unwrap(); // real workspace package (no severity yet)

    let mut agg = Aggregation::default();
    // pkg-bar has a changeset-driven Minor bump; pkg-baz has nothing yet.
    agg.add(
        &pkg_bar,
        Severity::Minor,
        Source::FreshChangeset { id: "cs".to_string() },
    );

    let mut groups = GroupTable::default();
    let group_def = GroupDef {
        name: GroupName("fixed-grp".to_string()),
        kind: GroupKind::Fixed,
        members: vec![
            GroupMember::Package(pkg_foo.clone()),
            GroupMember::Package(pkg_bar.clone()),
            GroupMember::Package(pkg_baz.clone()),
        ],
    };
    groups.fixed.insert(group_def.name.clone(), group_def);

    // Only pkg-bar and pkg-baz are in the workspace; pkg-foo is stale.
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_bar.clone(), Version::semver(1, 0, 0));
    base_versions.insert(pkg_baz.clone(), Version::semver(1, 0, 0));

    let changed = union_fixed(&mut agg, &groups, &base_versions);

    // pkg_baz had no severity but should now have Minor propagated from pkg_bar.
    assert!(
        changed,
        "union_fixed must return true because pkg-baz received a propagated severity"
    );
    assert_eq!(
        agg.severities().get(&pkg_baz),
        Some(&Severity::Minor),
        "real member pkg-baz must receive the propagated Minor severity"
    );
    // The stale member must never enter severities.
    assert!(
        !agg.severities().contains_key(&pkg_foo),
        "stale group member pkg-foo must NOT be inserted into severities (would crash cascade \
             with a misleading MissingField error)"
    );

    let unknown_diags: Vec<_> = agg
        .diagnostics
        .iter()
        .filter(|d| d.code == callisto_model::DiagnosticCode::UnknownPackage)
        .collect();
    assert!(
        !unknown_diags.is_empty(),
        "must emit an UnknownPackage diagnostic for stale fixed group member; \
             got diagnostics: {:?}",
        agg.diagnostics
    );
}

fn linked_group(name: &str, members: &[PackageId]) -> GroupTable {
    let mut groups = GroupTable::default();
    let group_def = GroupDef {
        name: GroupName(name.to_string()),
        kind: GroupKind::Linked,
        members: members.iter().cloned().map(GroupMember::Package).collect(),
    };
    groups.linked.insert(group_def.name.clone(), group_def);
    groups
}

#[test]
fn test_union_linked_propagates_severity_from_named_member() {
    let pkg_a = PackageId::parse("pkg-a").unwrap();
    let pkg_b = PackageId::parse("pkg-b").unwrap();

    let mut agg = Aggregation::default();
    agg.add(&pkg_b, Severity::Minor, Source::FreshChangeset { id: "cs".to_string() });

    let groups = linked_group("linked-pair", &[pkg_a.clone(), pkg_b.clone()]);

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_a.clone(), Version::semver(1, 0, 0));
    base_versions.insert(pkg_b.clone(), Version::semver(1, 0, 0));

    let changed = union_linked(&mut agg, &groups, &base_versions);

    assert!(changed);
    assert_eq!(agg.severities().get(&pkg_a), Some(&Severity::Minor));
    assert_eq!(agg.severities().get(&pkg_b), Some(&Severity::Minor));
    assert_eq!(
        agg.reasons().get(&pkg_a),
        Some(&BumpReason::LinkedGroupUnion {
            group: GroupName("linked-pair".to_string()),
        })
    );
}

#[test]
fn test_union_linked_does_not_downgrade_higher_existing_severity() {
    let pkg_a = PackageId::parse("pkg-a").unwrap();
    let pkg_b = PackageId::parse("pkg-b").unwrap();

    let mut agg = Aggregation::default();
    agg.add(&pkg_a, Severity::Major, Source::FreshChangeset { id: "cs".to_string() });
    agg.add(&pkg_b, Severity::Minor, Source::FreshChangeset { id: "cs".to_string() });
    agg.seeds.insert(
        pkg_a.clone(),
        Seed::new(
            Severity::Major,
            Source::Inference {
                commits: 1,
                remapped: false,
            },
        ),
    );

    let groups = linked_group("linked-pair", &[pkg_a.clone(), pkg_b.clone()]);

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_a.clone(), Version::semver(1, 0, 0));
    base_versions.insert(pkg_b.clone(), Version::semver(1, 0, 0));

    let changed = union_linked(&mut agg, &groups, &base_versions);

    assert!(changed);
    assert_eq!(agg.severities().get(&pkg_a), Some(&Severity::Major));
    assert_eq!(agg.severities().get(&pkg_b), Some(&Severity::Major));
}

#[test]
fn test_union_linked_noop_when_no_member_named() {
    let pkg_a = PackageId::parse("pkg-a").unwrap();
    let pkg_b = PackageId::parse("pkg-b").unwrap();

    let mut agg = Aggregation::default();
    let groups = linked_group("linked-pair", &[pkg_a.clone(), pkg_b.clone()]);

    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_a.clone(), Version::semver(1, 0, 0));
    base_versions.insert(pkg_b.clone(), Version::semver(1, 0, 0));

    let changed = union_linked(&mut agg, &groups, &base_versions);

    assert!(!changed);
    assert!(agg.severities().is_empty());
}

/// A Git failure while inferring severity fails `aggregate()` instead of leaving the package with no bump.
#[test]
fn test_aggregate_inference_error_fails_the_command() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(1, 0, 0));

    struct AlwaysErrorInference;
    impl SeverityInference for AlwaysErrorInference {
        fn infer(
            &self,
            _git: &GitAccess<'_>,
            _windows: &[InferenceWindowSpec],
        ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
            Err(GraphError::Vcs(callisto_model::vcs::VcsError::Git(
                "simulated inference failure".into(),
            )))
        }
    }

    let result = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &AlwaysErrorInference,
    );

    assert!(
        matches!(&result, Err(GraphError::Vcs(_))),
        "aggregate() must fail when SeverityInference::infer returns Err; got {:?}",
        result.as_ref().map(|_| ())
    );
}

#[test]
fn test_aggregate_broken_repository_fails_naming_git_log() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "feat: initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(1, 0, 0));

    let sha = git.resolve_commit("HEAD").unwrap().unwrap();
    let sha = sha.as_str();
    let object = root.join(".git/objects").join(&sha[..2]).join(&sha[2..]);
    std::fs::remove_file(&object).unwrap();

    let result = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &crate::infer::CommitInference,
    );

    let message = result.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(message.contains("git log"), "{message}");
}

#[test]
fn test_aggregate_repository_with_no_commits_infers_nothing() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(1, 0, 0));

    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &crate::infer::CommitInference,
    )
    .unwrap();

    assert!(agg.severities().is_empty());
}

/// Spec: a bare-name `[[package]]` rule in callisto.toml must match a workspace
/// package with a prefixed ID (e.g. `cargo/pkg-a`) via `PackageId::matches()`.
/// The previous `id == &pkg.id` structural equality check was silently inert for
/// prefixed package IDs when the config rule used a bare name.
#[test]
fn test_aggregate_bare_name_config_policy_matches_prefixed_package() {
    use crate::config::resolve::PreMajorInferencePolicy;
    use std::sync::atomic::AtomicBool;

    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    // Config uses a BARE name, but the workspace package has a PREFIXED ID.
    // PackageId::matches() must bridge the gap; == does not.
    std::fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/pkg-a\"\npre-major-inference = \"conservative\"\n",
    )
    .unwrap();

    let pkg_id = PackageId::parse("cargo/pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(0, 1, 0));

    struct PolicyCapturingInference2 {
        saw_non_off: AtomicBool,
    }
    impl SeverityInference for PolicyCapturingInference2 {
        fn infer(
            &self,
            _git: &GitAccess<'_>,
            windows: &[InferenceWindowSpec],
        ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
            if windows
                .iter()
                .any(|window| window.policy != PreMajorInferencePolicy::Off)
            {
                self.saw_non_off.store(true, Ordering::SeqCst);
            }
            Ok(vec![None; windows.len()])
        }
    }

    let capturing = PolicyCapturingInference2 {
        saw_non_off: AtomicBool::new(false),
    };
    aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &capturing,
    )
    .unwrap();

    assert!(
        capturing.saw_non_off.load(Ordering::SeqCst),
        "a bare-name [[package]] rule must match a prefixed package ID via \
             PackageId::matches(); the old == comparison was silently inert for \
             cargo/pkg-a when callisto.toml uses match = \"cargo/pkg-a\""
    );
}

/// Spec: during a pre-release cycle (PreMode::Pre), aggregate() must NOT populate
/// agg.consumed. Changesets must remain on disk so they can be re-applied when the
/// cycle exits. The previous code unconditionally pushed to consumed regardless of
/// the PreState passed in.
#[test]
fn test_aggregate_does_not_consume_changesets_during_pre_mode() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    std::fs::write(
        cs_dir.join("some-feature.md"),
        "---\n\"pkg-a\": minor\n---\n\nA feature in pre mode.\n",
    )
    .unwrap();

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(1, 0, 0));

    let pre_state =
        callisto_model::format::PreState::entering("next", [("pkg-a".to_string(), Version::semver(1, 0, 0))]);

    let inference = RecordingInference::default();
    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        Some(&pre_state),
        &inference,
    )
    .unwrap();

    assert!(
        agg.consumed.is_empty(),
        "changesets must NOT be consumed during a pre-release cycle (PreMode::Pre); \
             agg.consumed must be empty but got: {:?}",
        agg.consumed
    );
}

/// The pre-mode changelog baseline must key `initialVersions` by `PackageId::name()`, not `display_name()`.
#[test]
fn test_aggregate_pre_mode_changelog_baseline_reads_the_qualified_key() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    std::fs::write(
        cs_dir.join("some-feature.md"),
        "---\n\"npm/pkg-a\": minor\n---\n\nA feature in pre mode.\n",
    )
    .unwrap();

    let pkg_id = PackageId::parse("npm/pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    // Far from the pinned pre-cycle baseline, so a key-lookup miss falling back to this is caught below.
    base_versions.insert(pkg_id.clone(), Version::semver(9, 9, 9));

    let pre_state =
        callisto_model::format::PreState::entering("next", [("npm/pkg-a".to_string(), Version::semver(1, 2, 3))]);

    let inference = RecordingInference::default();
    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        Some(&pre_state),
        &inference,
    )
    .unwrap();

    let cl_input = agg
        .changelog_inputs
        .get(&pkg_id)
        .expect("changeset entry must produce a changelog input");

    assert_eq!(
        cl_input.from.render(),
        "1.2.3",
        "pre-mode changelog baseline must resolve pre.json's pinned initialVersions \
             entry via the bare-name key, not fall through to base_versions (9.9.9) because \
             a display_name() lookup (\"npm/pkg-a\") missed the bare-name (\"pkg-a\") key"
    );
}

/// Spec: `aggregate()` must pass the per-package `pre_major_inference` policy from
/// `config.packages` into `InferenceWindowSpec`, not always hardcode `OFF`.
#[test]
fn test_aggregate_pre_major_inference_policy_applied() {
    use crate::config::resolve::PreMajorInferencePolicy;
    use std::sync::atomic::AtomicBool;

    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    // Write a callisto.toml with pre_major_inference = "conservative" for pkg-a.
    // The [[package]] section requires a `match` field (pattern to match package names).
    std::fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/pkg-a\"\npre-major-inference = \"conservative\"\n",
    )
    .unwrap();

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(0, 1, 0));

    // An inference impl that records whether it received a non-OFF policy.
    struct PolicyCapturingInference {
        saw_non_off: AtomicBool,
    }
    impl SeverityInference for PolicyCapturingInference {
        fn infer(
            &self,
            _git: &GitAccess<'_>,
            windows: &[InferenceWindowSpec],
        ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
            if windows
                .iter()
                .any(|window| window.policy != PreMajorInferencePolicy::Off)
            {
                self.saw_non_off.store(true, Ordering::SeqCst);
            }
            Ok(vec![None; windows.len()])
        }
    }

    let capturing = PolicyCapturingInference {
        saw_non_off: AtomicBool::new(false),
    };
    aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &capturing,
    )
    .unwrap();

    assert!(
        capturing.saw_non_off.load(Ordering::SeqCst),
        "aggregate() must pass the per-package pre_major_inference policy from config.packages \
             into InferenceWindowSpec; received OFF even though callisto.toml sets conservative"
    );
}

/// A rule for another ecosystem (`cargo/pkg`, conservative) declared first must not shadow the rule for the
/// package's own ecosystem (`npm/pkg`, OFF): the package has no Cargo manifest, so only the npm rule applies.
///
/// Two AtomicBool flags:
/// - invoked: true if infer() was called at all (proves the package is pre-1.0 and
///   pre-major-inference was consulted; distinguishes OFF-applied from never-called).
/// - saw_non_off: true if infer() received a non-OFF policy (the other ecosystem's rule leaked).
#[test]
fn test_pre_major_inference_rule_for_another_ecosystem_does_not_shadow_the_packages_own() {
    use crate::config::resolve::PreMajorInferencePolicy;
    use std::sync::atomic::AtomicBool;

    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();

    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    // `cargo/pkg` (conservative) is declared first, `npm/pkg` (off) second. The package's own manifest is npm, so
    // only the `npm/pkg` rule is ecosystem-eligible and OFF applies.
    std::fs::write(
            root.join("callisto.toml"),
            "[[package]]\nmatch = \"cargo/pkg\"\npre-major-inference = \"conservative\"\n\n[[package]]\nmatch = \"npm/pkg\"\npre-major-inference = \"off\"\n",
        )
        .unwrap();

    let pkg_id = PackageId::Prefixed {
        ecosystem: Ecosystem::Npm,
        name: "pkg".to_string(),
    };
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    // Version 0.1.0 (pre-1.0) ensures pre-major-inference is consulted.
    base_versions.insert(pkg_id.clone(), Version::semver(0, 1, 0));

    struct PolicyCapturingInference {
        invoked: AtomicBool,
        saw_non_off: AtomicBool,
    }
    impl SeverityInference for PolicyCapturingInference {
        fn infer(
            &self,
            _git: &GitAccess<'_>,
            windows: &[InferenceWindowSpec],
        ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
            // Set invoked before any policy check so we can distinguish
            // OFF-policy-applied from never-called.
            self.invoked.store(true, Ordering::SeqCst);
            if windows
                .iter()
                .any(|window| window.policy != PreMajorInferencePolicy::Off)
            {
                self.saw_non_off.store(true, Ordering::SeqCst);
            }
            Ok(vec![None; windows.len()])
        }
    }

    let capturing = PolicyCapturingInference {
        invoked: AtomicBool::new(false),
        saw_non_off: AtomicBool::new(false),
    };
    aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &capturing,
    )
    .unwrap();

    assert!(
        capturing.invoked.load(Ordering::SeqCst),
        "inference was never invoked; fixture is wrong and cannot distinguish OFF policy \
             from no invocation. Ensure Version::semver(0, 1, 0) is in base_versions so the \
             package is pre-1.0 and pre-major-inference is consulted."
    );
    assert!(
        !capturing.saw_non_off.load(Ordering::SeqCst),
        "expected OFF policy from Prefixed rule (npm/pkg); Bare rule (conservative) was \
             applied instead. Two-pass specificity is required: Prefixed rules must win over \
             Bare rules regardless of declaration order."
    );
}

/// Inference sees the policy of the glob that matches a pre-1.0 package no exact rule names; an exact rule beats it.
#[test]
fn test_pre_major_inference_policy_comes_from_a_glob_rule_unless_an_exact_rule_matches() {
    use crate::config::resolve::PreMajorInferencePolicy;

    struct PolicyCapturingInference {
        seen: Mutex<Vec<PreMajorInferencePolicy>>,
    }
    impl SeverityInference for PolicyCapturingInference {
        fn infer(
            &self,
            _git: &GitAccess<'_>,
            windows: &[InferenceWindowSpec],
        ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
            self.seen
                .lock()
                .unwrap()
                .extend(windows.iter().map(|window| window.policy));
            Ok(vec![None; windows.len()])
        }
    }

    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    // The glob is declared first: the exact rule still wins for `pkg-b`, whatever the declaration order.
    std::fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/pkg-*\"\npre-major-inference = \"conservative\"\n\n\
         [[package]]\nmatch = \"cargo/pkg-b\"\npre-major-inference = \"conservative-feat\"\n",
    )
    .unwrap();

    let id_a = PackageId::parse("pkg-a").unwrap();
    let id_b = PackageId::parse("pkg-b").unwrap();
    let graph = TwoPackageGraph {
        packages: vec![make_pkg(id_a.clone()), make_pkg(id_b.clone())],
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(id_a.clone(), Version::semver(0, 1, 0));
    base_versions.insert(id_b.clone(), Version::semver(0, 1, 0));

    let capturing = PolicyCapturingInference {
        seen: Mutex::new(Vec::new()),
    };
    aggregate(
        &graph,
        &identity_for_all(graph.packages.iter()),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &capturing,
    )
    .unwrap();

    // Windows arrive in graph order: `pkg-a`, then `pkg-b`.
    assert_eq!(
        capturing.seen.into_inner().unwrap(),
        [
            PreMajorInferencePolicy::Conservative,
            PreMajorInferencePolicy::ConservativeFeat
        ]
    );
}

/// A changeset matched for the first time in pre mode is recorded into `new_pre_changesets`, not `consumed`.
#[test]
fn test_pre_mode_first_match_is_recorded_not_consumed() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);

    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    std::fs::write(
        cs_dir.join("cool-thing.md"),
        "---\npkg-a: minor\n---\n\nAdds a thing.\n",
    )
    .unwrap();
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(0, 1, 0));

    let mut initial_versions = indexmap::IndexMap::new();
    initial_versions.insert("pkg-a".to_string(), Version::semver(0, 1, 0));
    let pre_state = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        initial_versions,
        Vec::new(),
    );

    let inference = crate::infer::NoInference;
    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        Some(&pre_state),
        &inference,
    )
    .unwrap();

    assert_eq!(
        agg.new_pre_changesets,
        vec!["cool-thing".to_string()],
        "a changeset matched for the first time in pre mode must be recorded as new"
    );
    assert!(
        agg.consumed.is_empty(),
        "pre mode must never add a changeset to `consumed` (would delete it from disk); got: {:?}",
        agg.consumed
    );
    assert_eq!(
        agg.changelog_inputs.get(&pkg_id).map(|i| i.entries.len()),
        Some(1),
        "a newly-seen pre-mode changeset must produce exactly one changelog entry"
    );
}

/// A changeset id already in `pre.json` plans nothing on rerun: no severity, no changelog entry, no new id.
#[test]
fn test_pre_mode_already_recorded_changeset_plans_nothing_on_rerun() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);

    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    std::fs::write(
        cs_dir.join("cool-thing.md"),
        "---\npkg-a: minor\n---\n\nAdds a thing.\n",
    )
    .unwrap();
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(0, 1, 0));

    let mut initial_versions = indexmap::IndexMap::new();
    initial_versions.insert("pkg-a".to_string(), Version::semver(0, 1, 0));
    let pre_state = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        initial_versions,
        // Simulates a prior `version` run already having recorded this id.
        vec!["cool-thing".to_string()],
    );

    let inference = crate::infer::NoInference;
    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        Some(&pre_state),
        &inference,
    )
    .unwrap();

    assert!(
        agg.new_pre_changesets.is_empty(),
        "an already-recorded pre-mode changeset must not be reported as new; got: {:?}",
        agg.new_pre_changesets
    );
    assert!(
        agg.consumed.is_empty(),
        "pre mode must never delete a changeset from disk, recorded or not; got: {:?}",
        agg.consumed
    );
    assert!(
        !agg.severities().contains_key(&pkg_id),
        "an already-recorded changeset must not bump the package again; got: {:?}",
        agg.severities().get(&pkg_id)
    );
    assert!(
        !agg.changelog_inputs.contains_key(&pkg_id),
        "an already-recorded pre-mode changeset must not produce a new changelog entry on rerun; \
             got: {:?}",
        agg.changelog_inputs.get(&pkg_id)
    );
}

/// A new changeset naming a package whose earlier changeset is already recorded still bumps it, at the higher severity.
#[test]
fn test_pre_mode_new_changeset_counts_the_recorded_ones_toward_severity() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);

    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    std::fs::write(
        cs_dir.join("cool-thing.md"),
        "---\npkg-a: minor\n---\n\nAdds a thing.\n",
    )
    .unwrap();
    std::fs::write(
        cs_dir.join("small-fix.md"),
        "---\npkg-a: patch\n---\n\nFixes a thing.\n",
    )
    .unwrap();
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id.clone(), Version::semver(0, 1, 0));

    let mut initial_versions = indexmap::IndexMap::new();
    initial_versions.insert("pkg-a".to_string(), Version::semver(0, 1, 0));
    let pre_state = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        initial_versions,
        vec!["cool-thing".to_string()],
    );

    let inference = crate::infer::NoInference;
    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        Some(&pre_state),
        &inference,
    )
    .unwrap();

    assert_eq!(agg.new_pre_changesets, vec!["small-fix".to_string()]);
    assert_eq!(
        agg.severities().get(&pkg_id),
        Some(&Severity::Minor),
        "the recorded minor changeset must still set the severity the new patch changeset is added to"
    );
    assert_eq!(
        agg.changelog_inputs.get(&pkg_id).map(|input| input.entries.len()),
        Some(1),
        "only the new changeset is logged"
    );
}

/// With no changeset on disk in pre mode, nothing is new.
#[test]
fn test_pre_mode_no_changesets_at_all_has_no_active_changeset() {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let pkg_id = PackageId::parse("pkg-a").unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(pkg_id.clone()),
    };
    let cfg = crate::config::load(root).unwrap();
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let mut base_versions = BTreeMap::new();
    base_versions.insert(pkg_id, Version::semver(0, 1, 0));

    let mut initial_versions = indexmap::IndexMap::new();
    initial_versions.insert("pkg-a".to_string(), Version::semver(0, 1, 0));
    let pre_state = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        initial_versions,
        Vec::new(),
    );

    let inference = crate::infer::NoInference;
    let agg = aggregate(
        &graph,
        &identity_for(&graph.pkg),
        &cfg,
        &git,
        &tags,
        &base_versions,
        Some(&pre_state),
        &inference,
    )
    .unwrap();

    assert!(agg.new_pre_changesets.is_empty());
}

#[test]
fn changeset_listing_skips_the_readme_and_other_files_and_treats_a_missing_directory_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert!(list_changeset_files(&dir.path().join(".changeset")).unwrap().is_empty());

    let changesets = dir.path().join(".changeset");
    std::fs::create_dir(&changesets).unwrap();
    for name in ["b.md", "a.md", "README.md", "config.json", "pre.json"] {
        std::fs::write(changesets.join(name), "x").unwrap();
    }
    std::fs::create_dir(changesets.join("nested.md")).unwrap();

    let names: Vec<_> = list_changeset_files(&changesets)
        .unwrap()
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["a.md", "b.md"]);
}

/// An editor lock file such as `.#x.md` is a dangling link, not a changeset: it must not stop the run.
#[cfg(unix)]
#[test]
fn changeset_listing_skips_a_dangling_link() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(dir.path().join("missing.md"), dir.path().join(".#x.md")).unwrap();
    std::fs::write(dir.path().join("real.md"), "x").unwrap();
    let names: Vec<_> = list_changeset_files(dir.path())
        .unwrap()
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["real.md"]);
}

/// An entry that cannot be inspected for any other reason must stop the run and name the entry.
#[cfg(unix)]
#[test]
fn changeset_listing_errors_on_a_link_loop_and_names_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(dir.path().join("loop.md"), dir.path().join("loop.md")).unwrap();
    let error = list_changeset_files(dir.path()).unwrap_err();
    assert!(error.to_string().contains("loop.md"), "{error}");
}

#[test]
fn loading_changesets_surfaces_a_directory_that_cannot_be_listed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".changeset"), "not a directory").unwrap();
    let cfg = crate::config::load(dir.path()).unwrap();
    assert!(load_changesets_permissive(dir.path(), &cfg).is_err());
}

#[test]
fn changeset_listing_errors_when_the_path_is_not_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    let not_a_directory = dir.path().join("file");
    std::fs::write(&not_a_directory, "x").unwrap();
    assert!(list_changeset_files(&not_a_directory).is_err());
}

/// Aggregates a pre cycle whose `pre.json` already records `recorded`, over `changesets` written as files.
fn aggregate_pre_cycle<I: SeverityInference>(
    packages: &[&str],
    changesets: &[(&str, &str)],
    recorded: &[&str],
    group: Option<GroupKind>,
    inference: &I,
) -> Aggregation {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    let cs_dir = root.join(".changeset");
    std::fs::create_dir_all(&cs_dir).unwrap();
    for (id, body) in changesets {
        std::fs::write(cs_dir.join(format!("{id}.md")), body).unwrap();
    }
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);

    let ids: Vec<PackageId> = packages.iter().map(|name| PackageId::parse(name).unwrap()).collect();
    let graph = TwoPackageGraph {
        packages: ids.iter().cloned().map(make_pkg).collect(),
    };
    let mut cfg = crate::config::load(root).unwrap();
    if let Some(kind) = group {
        let group = GroupDef {
            name: GroupName("pair".to_string()),
            kind,
            members: ids.iter().cloned().map(GroupMember::Package).collect(),
        };
        match kind {
            GroupKind::Fixed => cfg.groups.fixed.insert(group.name.clone(), group),
            GroupKind::Linked => cfg.groups.linked.insert(group.name.clone(), group),
        };
    }
    let runner = RealGitRunner;
    let git = GitAccess::new(root, &runner);
    let tags = crate::tags::TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let base_versions: BTreeMap<_, _> = ids.iter().map(|id| (id.clone(), Version::semver(1, 0, 0))).collect();
    let pre_state = callisto_model::format::PreState::v2(
        callisto_model::format::PreMode::Pre,
        "beta".to_string(),
        packages
            .iter()
            .map(|name| (name.to_string(), Version::semver(1, 0, 0)))
            .collect(),
        recorded.iter().map(|id| id.to_string()).collect(),
    );
    aggregate(
        &graph,
        &identity_for_all(&graph.packages),
        &cfg,
        &git,
        &tags,
        &base_versions,
        Some(&pre_state),
        inference,
    )
    .unwrap()
}

/// A changeset recorded earlier in the cycle keeps its severity when fresh commits arrive; it must not erase them.
/// The fresh commits trigger the release and are its reason; the recorded changeset raises it to major.
#[test]
fn test_pre_mode_recorded_changeset_keeps_fresh_inference() {
    let commits = FixedCommitsInference {
        commits: vec![(CommitSha::parse(&"a".repeat(40)).unwrap(), "feat: thing".to_string())],
    };
    let agg = aggregate_pre_cycle(
        &["pkg-a"],
        &[("breaking", "---\npkg-a: major\n---\n\nBreaks.\n")],
        &["breaking"],
        None,
        &commits,
    );
    let pkg_a = PackageId::parse("pkg-a").unwrap();
    assert_eq!(agg.severities().get(&pkg_a), Some(&Severity::Major));
    assert!(
        matches!(
            agg.reasons().get(&pkg_a),
            Some(BumpReason::Inference { commits: 1, .. })
        ),
        "got: {:?}",
        agg.reasons().get(&pkg_a)
    );
}

/// A fresh changeset on one fixed-group member releases the group at the cycle's retained severity.
#[test]
fn test_pre_mode_fresh_group_member_releases_retained_member_at_group_severity() {
    let agg = aggregate_pre_cycle(
        &["pkg-a", "pkg-b"],
        &[
            ("breaking", "---\npkg-a: major\n---\n\nBreaks.\n"),
            ("small-fix", "---\npkg-b: patch\n---\n\nFixes.\n"),
        ],
        &["breaking"],
        Some(GroupKind::Fixed),
        &crate::infer::NoInference,
    );
    let [pkg_a, pkg_b] = ["pkg-a", "pkg-b"].map(|name| PackageId::parse(name).unwrap());
    let severities = agg.severities();
    assert_eq!(severities.get(&pkg_a), Some(&Severity::Major));
    assert_eq!(severities.get(&pkg_b), Some(&Severity::Major));
    let reasons = agg.reasons();
    assert!(
        matches!(reasons.get(&pkg_a), Some(BumpReason::FixedGroupUnion { .. })),
        "the fresh group union, not the recorded changeset, triggers pkg-a: {reasons:?}"
    );
    assert!(
        matches!(reasons.get(&pkg_b), Some(BumpReason::FixedGroupUnion { .. })),
        "got: {reasons:?}"
    );
}

/// A fixed group whose members hold only recorded changesets releases nothing.
#[test]
fn test_pre_mode_group_with_only_recorded_changesets_releases_nothing() {
    let agg = aggregate_pre_cycle(
        &["pkg-a", "pkg-b"],
        &[("breaking", "---\npkg-a: major\n---\n\nBreaks.\n")],
        &["breaking"],
        Some(GroupKind::Fixed),
        &crate::infer::NoInference,
    );
    assert!(agg.seeds.is_empty(), "got: {:?}", agg.seeds);
}

/// A linked group behaves like a fixed one here: the fresh member lifts the retained member's group to its severity.
#[test]
fn test_pre_mode_fresh_linked_member_releases_at_the_retained_severity() {
    let agg = aggregate_pre_cycle(
        &["pkg-a", "pkg-b"],
        &[
            ("breaking", "---\npkg-a: major\n---\n\nBreaks.\n"),
            ("small-fix", "---\npkg-b: patch\n---\n\nFixes.\n"),
        ],
        &["breaking"],
        Some(GroupKind::Linked),
        &crate::infer::NoInference,
    );
    let pkg_a = PackageId::parse("pkg-a").unwrap();
    let severities = agg.severities();
    assert_eq!(severities.get(&pkg_a), Some(&Severity::Major));
    assert_eq!(
        severities.get(&PackageId::parse("pkg-b").unwrap()),
        Some(&Severity::Major)
    );
    assert!(
        matches!(agg.reasons().get(&pkg_a), Some(BumpReason::LinkedGroupUnion { .. })),
        "the fresh group union, not the recorded changeset, explains the release: {:?}",
        agg.reasons().get(&pkg_a)
    );
}

/// A member a fixed group raised is not named for its linked group, so the linked target ignores it.
#[test]
fn test_linked_target_ignores_a_member_raised_only_by_another_group() {
    let [a, b, c] = ["pkg-a", "pkg-b", "pkg-c"].map(|name| PackageId::parse(name).unwrap());
    let mut agg = Aggregation::default();
    agg.add(&a, Severity::Patch, Source::FreshChangeset { id: "a".to_string() });
    agg.add(&c, Severity::Major, Source::FreshChangeset { id: "c".to_string() });
    let mut groups = linked_group("linked", &[a.clone(), b.clone()]);
    let fixed = GroupDef {
        name: GroupName("fixed".to_string()),
        kind: GroupKind::Fixed,
        members: vec![GroupMember::Package(b.clone()), GroupMember::Package(c.clone())],
    };
    groups.fixed.insert(fixed.name.clone(), fixed);
    let base_versions: BTreeMap<_, _> = [&a, &b, &c]
        .into_iter()
        .map(|id| (id.clone(), Version::semver(1, 0, 0)))
        .collect();

    union_fixed(&mut agg, &groups, &base_versions);
    union_linked(&mut agg, &groups, &base_versions);

    assert_eq!(agg.severities().get(&b), Some(&Severity::Major));
    assert_eq!(agg.severities().get(&a), Some(&Severity::Patch));
}

/// At equal severity the earlier source explains the bump, as before seeds kept every source.
#[test]
fn test_seed_reason_keeps_the_first_source_on_a_tie() {
    let mut seed = Seed::new(
        Severity::Minor,
        Source::Inference {
            commits: 2,
            remapped: false,
        },
    );
    seed.add(Severity::Minor, Source::FreshChangeset { id: "cs".to_string() });
    assert!(matches!(seed.reason(), BumpReason::Inference { commits: 2, .. }));
    seed.add(Severity::Major, Source::FreshChangeset { id: "big".to_string() });
    assert!(matches!(seed.reason(), BumpReason::Changeset { changesets } if changesets == ["big"]));
}

/// The fresh notes trigger the release and are its reason, even when a retained note sets a higher bump.
#[test]
fn test_seed_reason_is_the_fresh_trigger_over_a_higher_retained_note() {
    let mut seed = Seed::new(
        Severity::Major,
        Source::RetainedChangeset {
            id: "old-major".to_string(),
        },
    );
    seed.add(
        Severity::Minor,
        Source::RetainedChangeset {
            id: "old-minor".to_string(),
        },
    );
    for id in ["p1", "p2"] {
        seed.add(Severity::Patch, Source::FreshChangeset { id: id.to_string() });
    }
    assert_eq!(seed.severity(), Severity::Major);
    assert!(
        matches!(seed.reason(), BumpReason::Changeset { ref changesets } if changesets == &["p1", "p2"]),
        "got: {:?}",
        seed.reason()
    );
    seed.add(
        Severity::Major,
        Source::FreshChangeset {
            id: "new-major".to_string(),
        },
    );
    assert!(
        matches!(seed.reason(), BumpReason::Changeset { ref changesets } if changesets == &["new-major"]),
        "got: {:?}",
        seed.reason()
    );
}

struct NoneSeverityInference;

impl SeverityInference for NoneSeverityInference {
    fn infer(
        &self,
        _git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        let outcome = InferenceOutcome {
            severity: Severity::None,
            commit_count: 1,
            remapped: false,
            commits: Vec::new(),
        };
        Ok(vec![Some(outcome); windows.len()])
    }
}

/// Commits that infer no bump seed nothing.
#[test]
fn test_inference_of_no_bump_seeds_nothing() {
    let agg = aggregate_pre_cycle(&["pkg-a"], &[], &[], None, &NoneSeverityInference);
    assert!(agg.seeds.is_empty(), "got: {:?}", agg.seeds);
}

#[test]
fn a_changeset_named_twice_for_one_package_is_one_source_at_the_higher_severity() {
    let source = || Source::FreshChangeset { id: "cs".into() };
    let mut seed = Seed::new(Severity::Patch, source());
    seed.add(Severity::Minor, source());
    assert_eq!(seed.sources().count(), 1);
    assert_eq!(seed.severity(), Severity::Minor);
}

/// Real git that records every command and fails those whose arguments contain one of `fail`.
struct ScriptedGit {
    fail: &'static [&'static str],
    seen: Mutex<Vec<String>>,
}

impl ScriptedGit {
    fn failing(fail: &'static [&'static str]) -> Self {
        ScriptedGit {
            fail,
            seen: Mutex::new(Vec::new()),
        }
    }

    fn ran(&self, needle: &str) -> bool {
        self.seen.lock().unwrap().iter().any(|line| line.contains(needle))
    }
}

impl ScriptedGit {
    /// Records the call and fails it when it is one of the injected failures.
    fn admit(&self, program: &str, args: &[&str]) -> Result<(), CommandError> {
        let line = args.join(" ");
        self.seen.lock().unwrap().push(line.clone());
        if self.fail.iter().any(|needle| line.contains(needle)) {
            return Err(CommandError::Io {
                program: program.to_string(),
                message: format!("injected failure: {line}"),
            });
        }
        Ok(())
    }
}

impl CommandRunner for ScriptedGit {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        self.admit(program, args)?;
        RealGitRunner.run(program, args, cwd)
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        self.admit(program, args)?;
        RealGitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

/// An inference double whose activity and history needs are set per test; it counts `infer` calls, records the
/// window's `since`, and fails `infer` when inactive so a call that should not happen cannot pass silently.
struct ProbeInference {
    active: bool,
    full_history: bool,
    calls: AtomicUsize,
    since: Mutex<Option<CommitSha>>,
}

impl ProbeInference {
    fn new(active: bool, full_history: bool) -> Self {
        ProbeInference {
            active,
            full_history,
            calls: AtomicUsize::new(0),
            since: Mutex::new(None),
        }
    }
}

impl SeverityInference for ProbeInference {
    fn infer(
        &self,
        _git: &GitAccess<'_>,
        windows: &[InferenceWindowSpec],
    ) -> Result<Vec<Option<InferenceOutcome>>, GraphError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.since.lock().unwrap() = windows[0].since.clone();
        if !self.active {
            return Err(GraphError::Vcs(callisto_model::vcs::VcsError::Git(
                "injected inference failure".into(),
            )));
        }
        let outcome = InferenceOutcome {
            severity: Severity::Patch,
            commit_count: 1,
            remapped: false,
            commits: Vec::new(),
        };
        Ok(vec![Some(outcome); windows.len()])
    }

    fn requires_full_history(&self) -> bool {
        self.full_history
    }

    fn is_active(&self) -> bool {
        self.active
    }
}

/// An auto package whose release tag points at another annotated tag, so working out the inference window has to ask
/// git for the tag's commit, plus a pending patch changeset for it.
fn auto_package_with_tag_of_tag() -> (tempfile::TempDir, SinglePackageGraph, CommitSha) {
    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    std::fs::write(root.join("README.md"), "hello\n").unwrap();
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "initial commit"]);
    run_git(root, &["tag", "-a", "inner", "-m", "inner"]);
    run_git(root, &["tag", "-a", "pkg-a@1.0.0", "-m", "outer", "inner"]);
    std::fs::create_dir_all(root.join(".changeset")).unwrap();
    std::fs::write(root.join(".changeset/fix.md"), "---\npkg-a: patch\n---\n\nFix a bug.\n").unwrap();
    let head = callisto_fixtures::git::git_command()
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .unwrap();
    let head = CommitSha::parse(String::from_utf8_lossy(&head.stdout).trim()).unwrap();
    let graph = SinglePackageGraph {
        pkg: make_pkg(PackageId::parse("pkg-a").unwrap()),
    };
    (ws_dir, graph, head)
}

/// Real git whose bulk tag listing answers as Git before 2.44 did: a tag of a tag peels one level, to the inner tag, so
/// the listing names no commit for it.
struct LegacyTagListing;

impl CommandRunner for LegacyTagListing {
    fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
        let mut output = RealGitRunner.run(program, args, cwd)?;
        if args.first() == Some(&"for-each-ref") && args.iter().any(|arg| arg.contains("%(*objectname)")) {
            output.stdout = output
                .stdout
                .lines()
                .map(|line| {
                    let mut fields: Vec<String> = line.split('\0').map(str::to_owned).collect();
                    if fields.len() == 5 && fields[1] == "tag" {
                        let tag = RealGitRunner.run("git", &["cat-file", "tag", &fields[2]], cwd).unwrap();
                        let mut header = tag.stdout.lines();
                        let inner = header.next().and_then(|line| line.strip_prefix("object ")).unwrap();
                        if header.next() == Some("type tag") {
                            fields[3] = "tag".to_owned();
                            fields[4] = inner.to_owned();
                        }
                    }
                    fields.join("\0") + "\n"
                })
                .collect();
        }
        Ok(output)
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        RealGitRunner.run_with_stdin(program, args, cwd, stdin)
    }
}

fn aggregate_with(
    root: &Path,
    graph: &SinglePackageGraph,
    runner: &dyn CommandRunner,
    inference: &ProbeInference,
) -> Result<Aggregation, GraphError> {
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(
        &GitAccess::new(root, &LegacyTagListing),
        graph,
        &Default::default(),
        &cfg,
    )
    .unwrap();
    let last = tags
        .last_tag(&graph.pkg.id)
        .expect("the fixture's release tag is the package's last tag");
    // The index holds no commit for the tag, so reading it starts a git process: a test that sees none ran is not
    // answered from the index.
    let lookup = ScriptedGit::failing(&["^{commit}"]);
    assert!(tags
        .commit_of(&GitAccess::new(root, &lookup), last.name.as_str())
        .is_err());
    assert!(lookup.ran("^{commit}"));
    aggregate(
        graph,
        &identity_for(&graph.pkg),
        &cfg,
        &GitAccess::new(root, runner),
        &tags,
        &BTreeMap::new(),
        None,
        inference,
    )
}

/// Disabled inference works out no window: no tag peel, no shallow check, no `infer` call, so failures injected into
/// all three leave the changeset-driven plan intact.
#[test]
fn disabled_inference_prepares_no_window_and_its_failures_do_not_reach_the_plan() {
    let (dir, graph, _) = auto_package_with_tag_of_tag();
    let runner = ScriptedGit::failing(&["^{commit}", "--is-shallow-repository"]);
    let inference = ProbeInference::new(false, false);

    let agg = aggregate_with(dir.path(), &graph, &runner, &inference).unwrap();

    assert_eq!(inference.calls.load(Ordering::SeqCst), 0);
    assert!(!runner.ran("^{commit}"), "{:?}", runner.seen.lock().unwrap());
    assert!(
        !runner.ran("--is-shallow-repository"),
        "{:?}",
        runner.seen.lock().unwrap()
    );
    assert_eq!(
        agg.seeds.get(&graph.pkg.id).map(Seed::severity),
        Some(Severity::Patch),
        "the pending changeset still plans a bump"
    );
}

/// Active inference asks git for the tag's commit, so the disabled test above would see that lookup fail.
#[test]
fn active_inference_resolves_the_window_through_git() {
    let (dir, graph, _) = auto_package_with_tag_of_tag();
    let runner = ScriptedGit::failing(&["^{commit}"]);
    let inference = ProbeInference::new(true, false);

    let result = aggregate_with(dir.path(), &graph, &runner, &inference);

    assert!(result.is_err());
    assert!(runner.ran("^{commit}"), "{:?}", runner.seen.lock().unwrap());
    assert_eq!(inference.calls.load(Ordering::SeqCst), 0);
}

/// Disabled inference never checks for full history, even when it says it would need it.
#[test]
fn disabled_inference_never_checks_for_full_history() {
    let (dir, graph, _) = auto_package_with_tag_of_tag();
    let runner = ScriptedGit::failing(&["--is-shallow-repository"]);
    let inference = ProbeInference::new(false, true);

    aggregate_with(dir.path(), &graph, &runner, &inference).unwrap();

    assert!(
        !runner.ran("--is-shallow-repository"),
        "{:?}",
        runner.seen.lock().unwrap()
    );
}

/// The shipped disabled inference answers both questions as disabled.
#[test]
fn no_inference_is_inactive_and_needs_no_history() {
    assert!(!crate::infer::NoInference.is_active());
    assert!(!crate::infer::NoInference.requires_full_history());
}

/// Active inference that needs no full history still gets its window and runs, without a shallow check.
#[test]
fn active_inference_without_full_history_still_runs() {
    let (dir, graph, head) = auto_package_with_tag_of_tag();
    let runner = ScriptedGit::failing(&["--is-shallow-repository"]);
    let inference = ProbeInference::new(true, false);

    aggregate_with(dir.path(), &graph, &runner, &inference).unwrap();

    assert_eq!(inference.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *inference.since.lock().unwrap(),
        Some(head),
        "the window starts at the peeled tag's commit"
    );
    assert!(
        !runner.ran("--is-shallow-repository"),
        "{:?}",
        runner.seen.lock().unwrap()
    );
}

/// Active inference that needs full history still fails in a shallow clone.
#[test]
fn active_inference_needing_full_history_fails_in_a_shallow_clone() {
    let (origin, _, _) = auto_package_with_tag_of_tag();
    run_git(origin.path(), &["commit", "-q", "--allow-empty", "-m", "second"]);
    let clone_dir = tempfile::tempdir().unwrap();
    let clone = clone_dir.path().join("clone");
    let url = format!("file://{}", origin.path().display());
    let status = callisto_fixtures::git::git_command()
        .args(["clone", "-q", "--depth", "1", "--no-single-branch", &url])
        .arg(&clone)
        .status()
        .unwrap();
    assert!(status.success());
    run_git(&clone, &["fetch", "-q", "--depth", "1", "origin", "tag", "pkg-a@1.0.0"]);
    let graph = SinglePackageGraph {
        pkg: make_pkg(PackageId::parse("pkg-a").unwrap()),
    };
    let inference = ProbeInference::new(true, true);

    let result = aggregate_with(&clone, &graph, &RealGitRunner, &inference);

    assert!(
        matches!(
            result,
            Err(GraphError::Vcs(callisto_model::vcs::VcsError::ShallowHistory))
        ),
        "{:?}",
        result.map(|_| ())
    );
    assert_eq!(inference.calls.load(Ordering::SeqCst), 0);
}

/// Auto packages sharing a lower bound share one history walk, and each still counts only the commits under its own
/// directory: two untagged packages and a tagged one cost two `git log` walks, not three.
#[test]
fn test_aggregate_walks_history_once_per_lower_bound() {
    struct CountingWalks(AtomicUsize);
    impl CommandRunner for CountingWalks {
        fn run(&self, program: &str, args: &[&str], cwd: &Path) -> Result<CommandOutput, CommandError> {
            if args.first() == Some(&"log") {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
            RealGitRunner.run(program, args, cwd)
        }

        fn run_with_stdin(
            &self,
            program: &str,
            args: &[&str],
            cwd: &Path,
            stdin: &[u8],
        ) -> Result<CommandOutput, CommandError> {
            RealGitRunner.run_with_stdin(program, args, cwd, stdin)
        }
    }

    let ws_dir = tempfile::tempdir().unwrap();
    let root = ws_dir.path();
    init_repo(root);
    let commit = |files: &[&str], message: &str| {
        for file in files {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), message).unwrap();
        }
        run_git(root, &["add", "."]);
        run_git(root, &["commit", "-q", "-m", message]);
    };
    commit(&["a/Cargo.toml", "b/Cargo.toml", "c/Cargo.toml"], "feat: add packages");
    run_git(
        root,
        &["-c", "tag.gpgSign=false", "tag", "-m", "release", "pkg-c@1.0.0"],
    );
    commit(&["a/src.rs"], "fix: a");
    commit(&["b/src.rs", "c/src.rs"], "fix: b and c");
    commit(&["c/lib.rs"], "feat: c");

    let package = |name: &str| {
        let manifest = ManifestDecl::new(
            format!("{name}/Cargo.toml"),
            ManifestRole::Canonical,
            ManifestFormat::CargoToml,
        )
        .unwrap();
        Package {
            manifests: vec![manifest],
            ..make_pkg(PackageId::parse(&format!("pkg-{name}")).unwrap())
        }
    };
    let graph = TwoPackageGraph {
        packages: vec![package("a"), package("b"), package("c")],
    };
    let runner = CountingWalks(AtomicUsize::new(0));
    let git = GitAccess::new(root, &runner);
    let cfg = crate::config::load(root).unwrap();
    let tags = TagIndex::build(&git, &graph, &Default::default(), &cfg).unwrap();
    let base_versions = graph
        .packages
        .iter()
        .map(|pkg| (pkg.id.clone(), Version::semver(1, 0, 0)))
        .collect();
    runner.0.store(0, Ordering::SeqCst);

    let agg = aggregate(
        &graph,
        &identity_for_all(graph.packages.iter()),
        &cfg,
        &git,
        &tags,
        &base_versions,
        None,
        &crate::infer::CommitInference,
    )
    .unwrap();

    assert_eq!(runner.0.load(Ordering::SeqCst), 2, "one walk per distinct lower bound");
    let subjects = |name: &str| -> Vec<String> {
        agg.inference_commits[&PackageId::parse(name).unwrap()]
            .iter()
            .map(|(_, subject)| subject.clone())
            .collect()
    };
    assert_eq!(subjects("pkg-a"), ["a", "add packages"]);
    assert_eq!(subjects("pkg-b"), ["b and c", "add packages"]);
    assert_eq!(subjects("pkg-c"), ["c", "b and c"]);
}
