use callisto_model::{CommandOutput, Ecosystem, Version};

use super::*;

fn stdout(text: &str) -> GitStdout {
    GitStdout::of(CommandOutput {
        exit_code: Some(0),
        stdout: text.to_owned(),
        stderr: String::new(),
    })
    .unwrap()
}

#[test]
fn decision_is_canonical_and_ecosystem_qualified() {
    let cargo = ReleasePackageId::new(Ecosystem::Cargo, "demo").unwrap();
    let npm = ReleasePackageId::new(Ecosystem::Npm, "demo").unwrap();
    let first = ReleaseDecisionV1::new(vec![
        ReleaseDecisionEntry {
            package: npm,
            target_version: Version::semver(1, 0, 0),
            reasons: vec![ReleaseInclusionReason::ExplicitSelection],
        },
        ReleaseDecisionEntry {
            package: cargo,
            target_version: Version::semver(1, 0, 0),
            reasons: vec![ReleaseInclusionReason::ExplicitSelection],
        },
    ])
    .unwrap();
    assert_eq!(first.entries()[0].package.to_string(), "cargo/demo");
    assert_ne!(first.entries()[0].package, first.entries()[1].package);
}

#[test]
fn release_commit_delta_parser_accepts_only_unambiguous_path_statuses() {
    let args = ["diff-tree", "--name-status"];
    assert_eq!(
        parse_name_status(
            &stdout("M\0Cargo.toml\0D\0.changeset/release.md\0A\0p\u{fc}ber/a\tb\0"),
            &args
        )
        .unwrap(),
        vec![
            ("M".to_string(), "Cargo.toml".to_string()),
            ("D".to_string(), ".changeset/release.md".to_string()),
            ("A".to_string(), "p\u{fc}ber/a\tb".to_string()),
        ]
    );
    assert!(parse_name_status(&stdout("R100\0old\0new\0"), &args).is_err());
    assert!(parse_name_status(&stdout("M\0"), &args).is_err());
}

#[test]
fn changeset_path_matches_only_direct_child_and_v3_archive_markdown_files() {
    assert!(is_changeset_path(".changeset/release.md", ".changeset"));
    assert!(is_changeset_path(".changeset/pre/release.md", ".changeset"));
    assert!(!is_changeset_path(".changeset/pre/nested/release.md", ".changeset"));
    assert!(!is_changeset_path(".changeset/README.md", ".changeset"));
    assert!(!is_changeset_path(".changeset/nested/release.md", ".changeset"));
    assert!(!is_changeset_path(".changesets/release.md", ".changeset"));
}

#[test]
fn root_changeset_dir_matches_only_root_level_markdown_files() {
    assert!(is_changeset_path("release.md", ""));
    assert!(!is_changeset_path("README.md", ""));
    assert!(!is_changeset_path("docs/notes.md", ""));
    assert!(!is_changeset_path("nested/release.md", ""));
}

/// Both malformed name-status lines surface as `GraphError::ReleaseCommand` (E164) with a
/// `CommandFailure::MalformedOutput` cause naming the real `git` program and args.
#[test]
fn release_commit_delta_parser_reports_malformed_output_not_stale_intent() {
    let args = ["diff-tree", "--name-status"];
    let err = parse_name_status(&stdout("R100\0old\0new\0"), &args).unwrap_err();
    match err {
        GraphError::ReleaseCommand {
            program,
            failure: CommandFailure::MalformedOutput { .. },
            ..
        } => assert_eq!(program, "git"),
        other => panic!("expected ReleaseCommand{{failure: MalformedOutput}}, got {other:?}"),
    }
}

struct FixedBlobRunner(&'static str);

impl CommandRunner for FixedBlobRunner {
    fn run(
        &self,
        _program: &str,
        _args: &[&str],
        _cwd: &std::path::Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        Ok(callisto_model::CommandOutput {
            exit_code: Some(0),
            stdout: self.0.to_string(),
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

/// Test-only: single-object equivalent of the batched
/// `git cat-file --batch` path production code now uses (see
/// `batch_manifest_blobs_at`/`resolve_batch_versions`), kept only so
/// the two tests below can exercise `parse_manifest_version`'s parsing
/// rules through a `CommandRunner` + single `git show` fetch, matching
/// how a plain manifest read works.
fn manifest_version_at<R: CommandRunner>(
    runner: &R,
    root: &std::path::Path,
    commit: &str,
    path: &str,
    ecosystem: Ecosystem,
) -> Result<Version, GraphError> {
    let source = git_file(runner, root, commit, path)?;
    parse_manifest_version(&source, path, ecosystem)
}

// toml_edit's `Index` impl panics on a missing table ("index not found") rather than returning None, so a
// Poetry-only pyproject.toml, a PEP 621 `dynamic = ["version"]` package, or a `Cargo.toml` with no `[package]`
// table must fail closed here, not panic.
#[test]
fn manifest_version_at_fails_closed_instead_of_panicking_on_missing_tables() {
    let cases: &[(&str, Ecosystem)] = &[
        ("[project]\nname = \"x\"\ndynamic = [\"version\"]\n", Ecosystem::Pypi),
        ("[workspace]\nmembers = [\"a\"]\n", Ecosystem::Cargo),
    ];
    for (source, ecosystem) in cases {
        let runner = FixedBlobRunner(source);
        let result = manifest_version_at(&runner, std::path::Path::new("."), "deadbeef", "Cargo.toml", *ecosystem);
        assert!(
            matches!(
                result,
                Err(GraphError::ReleaseCommand {
                    failure: CommandFailure::MalformedOutput { .. },
                    ..
                })
            ),
            "expected a clean ReleaseCommand{{MalformedOutput}} rejection (not a panic) for {ecosystem:?}, got {result:?}"
        );
    }
}

#[test]
fn manifest_version_at_still_resolves_poetry_fallback_and_normal_cargo() {
    let poetry = FixedBlobRunner("[tool.poetry]\nname = \"x\"\nversion = \"1.0.0\"\n");
    assert_eq!(
        manifest_version_at(
            &poetry,
            std::path::Path::new("."),
            "deadbeef",
            "pyproject.toml",
            Ecosystem::Pypi
        )
        .unwrap(),
        Version::parse("1.0.0", Ecosystem::Pypi.version_grammar()).unwrap()
    );

    let cargo = FixedBlobRunner("[package]\nname = \"x\"\nversion = \"1.2.3\"\n");
    assert_eq!(
        manifest_version_at(
            &cargo,
            std::path::Path::new("."),
            "deadbeef",
            "Cargo.toml",
            Ecosystem::Cargo
        )
        .unwrap(),
        Version::semver(1, 2, 3)
    );
}

/// A minimal fake [`DependencyResolver`] exposing a fixed set of
/// packages, each with one canonical Cargo manifest and a changelog --
/// just enough shape for [`derive_release_commit_decision`] to walk.
struct FixedManifestGraph {
    packages: Vec<Package>,
}

impl DependencyResolver for FixedManifestGraph {
    fn packages(&self) -> impl Iterator<Item = &Package> {
        self.packages.iter()
    }

    fn dependencies_of(&self, _id: &callisto_model::PackageId) -> impl Iterator<Item = &callisto_model::DepEdge> {
        std::iter::empty()
    }

    fn dependents_of(&self, _id: &callisto_model::PackageId) -> impl Iterator<Item = &callisto_model::DepEdge> {
        std::iter::empty()
    }
}

fn cargo_package(name: &str) -> Package {
    Package {
        id: callisto_model::PackageId::parse(&format!("cargo:{name}")).unwrap(),
        manifests: vec![callisto_model::ManifestDecl::new(
            format!("{name}/Cargo.toml"),
            callisto_model::ManifestRole::Canonical,
            callisto_model::ManifestFormat::CargoToml,
        )
        .unwrap()],
        changelog: Some(std::path::PathBuf::from(format!("{name}/CHANGELOG.md"))),
        release_trigger: callisto_model::ReleaseTrigger::Changeset,
        publish_to: Vec::new(),
        tag_template: None,
    }
}

fn publishing_cargo_package(name: &str) -> Package {
    Package {
        publish_to: vec![callisto_model::PublishTarget::CratesIo],
        ..cargo_package(name)
    }
}

fn cargo_manifest_source(name: &str, version: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\n")
}

/// Records every `run`/`run_with_stdin` invocation and answers each the
/// way a real `git` would for this test's fixed fixture, so
/// `derive_release_commit_decision` can be driven entirely in-memory.
/// `batch_calls` is the assertion this test cares about: it must land
/// on exactly 2 (one `cat-file --batch` per commit) no matter how many
/// canonical manifests `FixedManifestGraph` declares, proving the fix
/// replaced 2*N `git show` spawns with 2 total, not N-scaled batches.
struct CountingBatchRunner {
    release_commit: String,
    parent: String,
    decision_json: String,
    name_status: String,
    /// (commit, path) -> blob content; a path/commit pair with no entry
    /// here is answered as `missing`, matching real `git cat-file
    /// --batch` behavior for a path that doesn't exist at that commit.
    blobs: std::collections::BTreeMap<(String, String), String>,
    run_calls: std::sync::Mutex<Vec<(String, Vec<String>)>>,
    batch_calls: std::sync::Mutex<u32>,
}

impl CommandRunner for CountingBatchRunner {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        _cwd: &std::path::Path,
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.run_calls
            .lock()
            .unwrap()
            .push((program.to_string(), args.iter().map(|s| s.to_string()).collect()));

        let ok = |stdout: String| {
            Ok(callisto_model::CommandOutput {
                exit_code: Some(0),
                stdout,
                stderr: String::new(),
            })
        };
        let rev_parse_parent = format!("{}^", self.release_commit);
        let decision_object = format!("{}:./.callisto/release-decision.json", self.release_commit);
        if args.first().copied() == Some("rev-parse") && args.get(1).copied() == Some("HEAD") {
            return ok(self.release_commit.clone());
        }
        if args.first().copied() == Some("rev-parse") && args.get(1).copied() == Some(rev_parse_parent.as_str()) {
            return ok(self.parent.clone());
        }
        if args == ["rev-parse", "--show-prefix"] {
            return ok(String::new());
        }
        if args.first().copied() == Some("diff-tree") {
            // Fixtures are written `<status>\t<path>` per line; `-z` answers each field NUL-terminated.
            let fields = self.name_status.lines().flat_map(|line| line.split('\t'));
            return ok(fields.map(|field| format!("{field}\0")).collect());
        }
        if args.first().copied() == Some("show") && args.get(1).copied() == Some(decision_object.as_str()) {
            return ok(self.decision_json.clone());
        }
        panic!("unexpected `{program} {args:?}` in CountingBatchRunner::run");
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        _cwd: &std::path::Path,
        stdin: &[u8],
    ) -> Result<callisto_model::CommandOutput, callisto_model::CommandError> {
        self.run_calls
            .lock()
            .unwrap()
            .push((program.to_string(), args.iter().map(|s| s.to_string()).collect()));
        assert_eq!(program, "git");
        assert_eq!(args, ["cat-file", "--batch"]);
        *self.batch_calls.lock().unwrap() += 1;

        let requested = std::str::from_utf8(stdin).expect("test stdin is always valid UTF-8");
        let mut stdout = String::new();
        for object in requested.lines() {
            let (commit, path) = object
                .split_once(":./")
                .expect("object identifier must be commit:./path");
            match self.blobs.get(&(commit.to_string(), path.to_string())) {
                Some(content) => {
                    stdout.push_str(&format!("{} blob {}\n{}\n", "0".repeat(40), content.len(), content));
                }
                None => {
                    stdout.push_str(&format!("{object} missing\n"));
                }
            }
        }
        Ok(callisto_model::CommandOutput {
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
        })
    }
}

/// Builds a `Workspace` wired to `runner` and `packages`, matching the
/// fixture every `derive_release_commit_decision` test in this module
/// shares.
fn fixture_workspace<'a>(
    runner: &'a CountingBatchRunner,
    packages: Vec<Package>,
) -> Workspace<'a, CountingBatchRunner, FixedManifestGraph> {
    let config = crate::config::load(std::path::Path::new("/nonexistent-test-root")).unwrap();
    let graph = FixedManifestGraph { packages };
    Workspace {
        root: std::path::PathBuf::from("/nonexistent-test-root"),
        config,
        graph,
        tags: std::cell::OnceCell::new(),
        git: std::cell::OnceCell::new(),
        origin_cache: Default::default(),
        runner,
        manifest_cache: Default::default(),
        identity: crate::IdentityIndex::default(),
    }
}

/// AC: for a release commit touching multiple canonical manifests,
/// `derive_release_commit_decision` issues exactly 2 `git cat-file
/// --batch` invocations (one per commit) -- not 2*N separate `git show`
/// spawns, one per manifest per commit, as the pre-fix implementation
/// did.
#[test]
fn derive_release_commit_decision_issues_exactly_two_batch_invocations_for_multiple_manifests() {
    let release_commit_sha = "a".repeat(40);
    let parent_sha = "b".repeat(40);

    let packages = vec![cargo_package("pkg-a"), cargo_package("pkg-b"), cargo_package("pkg-c")];

    let bumps = [
        ("pkg-a", "1.0.0", "1.1.0"),
        ("pkg-b", "2.0.0", "2.1.0"),
        ("pkg-c", "3.0.0", "3.1.0"),
    ];

    let mut blobs = std::collections::BTreeMap::new();
    let mut entries = Vec::new();
    for (name, before, after) in bumps {
        let path = format!("{name}/Cargo.toml");
        blobs.insert((parent_sha.clone(), path.clone()), cargo_manifest_source(name, before));
        blobs.insert((release_commit_sha.clone(), path), cargo_manifest_source(name, after));
        let target = Version::parse(after, Ecosystem::Cargo.version_grammar()).unwrap();
        entries.push(ReleaseDecisionEntry {
            package: ReleasePackageId::new(Ecosystem::Cargo, name).unwrap(),
            target_version: target,
            reasons: vec![ReleaseInclusionReason::Changeset],
        });
    }
    let decision = ReleaseDecisionV1::new(entries)
        .unwrap()
        .consuming([".changeset/multi-pkg-minor.md".to_string()]);
    let decision_json = serde_json::to_string(&decision).unwrap();

    let name_status = [
        "A\t.callisto/release-decision.json".to_string(),
        "D\t.changeset/multi-pkg-minor.md".to_string(),
        "M\tpkg-a/Cargo.toml".to_string(),
        "M\tpkg-a/CHANGELOG.md".to_string(),
        "M\tpkg-b/Cargo.toml".to_string(),
        "M\tpkg-b/CHANGELOG.md".to_string(),
        "M\tpkg-c/Cargo.toml".to_string(),
        "M\tpkg-c/CHANGELOG.md".to_string(),
    ]
    .join("\n");

    let runner = CountingBatchRunner {
        release_commit: release_commit_sha.clone(),
        parent: parent_sha,
        decision_json,
        name_status,
        blobs,
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    };

    let workspace = fixture_workspace(&runner, packages);

    let release_commit = CommitSha::parse(&release_commit_sha).unwrap();
    let decision_path = std::path::Path::new(".callisto/release-decision.json");
    let result = derive_release_commit_decision(&workspace, &release_commit, decision_path);

    assert!(result.is_ok(), "expected Ok, got {result:?}");
    assert_eq!(
        *runner.batch_calls.lock().unwrap(),
        2,
        "expected exactly 2 `git cat-file --batch` invocations (one per commit) for 3 \
             canonical manifests, not one per manifest per commit"
    );
}

/// The same version commit with one more changed path, `extra`: verification stops at that path.
fn verify_with_extra_path(extra: &str) -> Result<ReleaseDecisionV1, GraphError> {
    verify_version_commit(&[".changeset/a-minor.md"], &[".changeset/a-minor.md"], extra)
}

/// A version commit of pkg-a that deletes `deleted` and records `recorded`.
fn verify_version_commit(recorded: &[&str], deleted: &[&str], extra: &str) -> Result<ReleaseDecisionV1, GraphError> {
    let release_commit_sha = "a".repeat(40);
    let parent_sha = "b".repeat(40);
    let mut blobs = std::collections::BTreeMap::new();
    blobs.insert(
        (parent_sha.clone(), "pkg-a/Cargo.toml".to_owned()),
        cargo_manifest_source("pkg-a", "1.0.0"),
    );
    blobs.insert(
        (release_commit_sha.clone(), "pkg-a/Cargo.toml".to_owned()),
        cargo_manifest_source("pkg-a", "1.1.0"),
    );
    let decision = ReleaseDecisionV1::new(vec![ReleaseDecisionEntry {
        package: ReleasePackageId::new(Ecosystem::Cargo, "pkg-a").unwrap(),
        target_version: Version::parse("1.1.0", Ecosystem::Cargo.version_grammar()).unwrap(),
        reasons: vec![ReleaseInclusionReason::Changeset],
    }])
    .unwrap()
    .consuming(recorded.iter().map(|path| path.to_string()));
    let mut name_status = vec![
        "A\t.callisto/release-decision.json".to_string(),
        "M\tpkg-a/Cargo.toml".to_string(),
        "M\tpkg-a/CHANGELOG.md".to_string(),
        "M\tCargo.lock".to_string(),
    ];
    name_status.extend(deleted.iter().map(|path| format!("D\t{path}")));
    name_status.extend((!extra.is_empty()).then(|| extra.to_string()));
    let name_status = name_status.join("\n");
    let runner = CountingBatchRunner {
        release_commit: release_commit_sha.clone(),
        parent: parent_sha,
        decision_json: serde_json::to_string(&decision).unwrap(),
        name_status,
        blobs,
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    };
    let workspace = fixture_workspace(&runner, vec![cargo_package("pkg-a")]);
    derive_release_commit_decision(
        &workspace,
        &CommitSha::parse(&release_commit_sha).unwrap(),
        std::path::Path::new(".callisto/release-decision.json"),
    )
}

/// Recorded changesets, deleted changesets, and whether the commit verifies.
type ConsumedCase<'a> = (&'a [&'a str], &'a [&'a str], bool);

/// The commit deletes exactly the changesets its decision records.
#[test]
fn a_version_commit_deletes_exactly_the_changesets_its_decision_records() {
    let a = ".changeset/a-minor.md";
    let b = ".changeset/b-patch.md";
    let cases: [ConsumedCase; 5] = [
        (&[a], &[a], true),
        (&[], &[], true),
        (&[a, b], &[a, b], true),
        (&[a], &[], false),
        (&[], &[a], false),
    ];
    for (recorded, deleted, verifies) in cases {
        match verify_version_commit(recorded, deleted, "") {
            Ok(_) => assert!(verifies, "{recorded:?} vs {deleted:?} must be refused"),
            Err(GraphError::ReleaseCommitVerificationFailed {
                reason: CommitVerificationFailure::ConsumedChangesetsDiffer,
                ..
            }) => assert!(!verifies, "{recorded:?} vs {deleted:?} must verify"),
            Err(other) => panic!("{recorded:?} vs {deleted:?}: {other:?}"),
        }
    }
    // Only deleted changeset files count: a deleted lockfile is not a consumed changeset.
    let result = verify_version_commit(&[a], &[a], "D\tpackages/web/pnpm-lock.yaml");
    assert!(result.is_ok(), "{result:?}");
}

/// A version commit may change manifests, lockfiles, changelogs, changesets and the decision file, anywhere.
#[test]
fn a_version_commit_that_changes_only_what_a_version_commit_changes_verifies() {
    for extra in [
        "M\tcrates/inner/Cargo.toml",
        "M\tpackages/web/pnpm-lock.yaml",
        "M\t.changeset/pre.json",
    ] {
        let result = verify_with_extra_path(extra);
        assert!(result.is_ok(), "{extra}: {result:?}");
    }
}

/// Anything else could change what is published or where, so a version commit that carries it is refused.
#[test]
fn a_version_commit_that_also_changes_anything_else_is_refused() {
    for path in [
        "build.rs",
        "src/lib.rs",
        ".npmrc",
        ".cargo/config.toml",
        "callisto.toml",
        ".github/actions/setup/action.yml",
        "pkg-a/Cargo.toml.bak",
        ".changeset/config.json",
    ] {
        match verify_with_extra_path(&format!("M\t{path}")) {
            Err(GraphError::ReleaseCommitVerificationFailed {
                reason: CommitVerificationFailure::UnexpectedPath { path: refused },
                ..
            }) => assert_eq!(refused, path),
            other => panic!("{path}: expected UnexpectedPath, got {other:?}"),
        }
    }
}

/// A merged commit whose actual `HEAD` differs from the commit
/// being verified must report `ReleaseCommitVerificationFailed{reason:
/// HeadMismatch}`, naming the *verified* commit -- not the fieldless `ReleaseIntentStale`.
#[test]
fn derive_release_commit_decision_reports_head_mismatch_distinctly() {
    let actual_head = "a".repeat(40);
    let claimed_commit = "c".repeat(40);

    let runner = CountingBatchRunner {
        release_commit: actual_head,
        parent: "b".repeat(40),
        decision_json: String::new(),
        name_status: String::new(),
        blobs: std::collections::BTreeMap::new(),
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    };
    let workspace = fixture_workspace(&runner, vec![]);

    let release_commit = CommitSha::parse(&claimed_commit).unwrap();
    let decision_path = std::path::Path::new(".callisto/release-decision.json");
    let err = derive_release_commit_decision(&workspace, &release_commit, decision_path).unwrap_err();

    match err {
        GraphError::ReleaseCommitVerificationFailed { commit, reason } => {
            assert_eq!(commit, release_commit);
            assert_eq!(reason, CommitVerificationFailure::HeadMismatch);
        }
        other => panic!("expected ReleaseCommitVerificationFailed{{HeadMismatch}}, got {other:?}"),
    }
}

/// A committed decision file that isn't valid JSON must report
/// `ReleaseDecisionDecode` naming the decision path -- distinct from
/// every `ReleaseCommitVerificationFailed` mismatch and from the fieldless `ReleaseIntentStale`.
#[test]
fn derive_release_commit_decision_reports_corrupt_decision_file_distinctly() {
    let release_commit_sha = "a".repeat(40);
    let parent_sha = "b".repeat(40);
    let packages = vec![cargo_package("pkg-a")];

    let name_status = [
        "A\t.callisto/release-decision.json".to_string(),
        "D\t.changeset/multi-pkg-minor.md".to_string(),
        "M\tpkg-a/Cargo.toml".to_string(),
        "M\tpkg-a/CHANGELOG.md".to_string(),
    ]
    .join("\n");

    let runner = CountingBatchRunner {
        release_commit: release_commit_sha.clone(),
        parent: parent_sha,
        decision_json: "{ not valid json".to_string(),
        name_status,
        blobs: std::collections::BTreeMap::new(),
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    };
    let workspace = fixture_workspace(&runner, packages);

    let release_commit = CommitSha::parse(&release_commit_sha).unwrap();
    let decision_path = std::path::Path::new(".callisto/release-decision.json");
    let err = derive_release_commit_decision(&workspace, &release_commit, decision_path).unwrap_err();

    match err {
        GraphError::ReleaseDecisionDecode { path, .. } => {
            assert_eq!(path, decision_path);
        }
        other => panic!("expected ReleaseDecisionDecode, got {other:?}"),
    }
}

/// A committed decision claiming a release package this
/// workspace never observes changing must report
/// `ReleaseCommitVerificationFailed{reason: ClaimedPackageNotObserved}`,
/// distinct from every other mismatch this function can report.
#[test]
fn derive_release_commit_decision_reports_claimed_package_not_observed_distinctly() {
    let release_commit_sha = "a".repeat(40);
    let parent_sha = "b".repeat(40);
    let packages = vec![cargo_package("pkg-a")];

    let mut blobs = std::collections::BTreeMap::new();
    blobs.insert(
        (parent_sha.clone(), "pkg-a/Cargo.toml".to_string()),
        cargo_manifest_source("pkg-a", "1.0.0"),
    );
    blobs.insert(
        (release_commit_sha.clone(), "pkg-a/Cargo.toml".to_string()),
        cargo_manifest_source("pkg-a", "1.1.0"),
    );

    let entries = vec![
        ReleaseDecisionEntry {
            package: ReleasePackageId::new(Ecosystem::Cargo, "pkg-a").unwrap(),
            target_version: Version::semver(1, 1, 0),
            reasons: vec![ReleaseInclusionReason::Changeset],
        },
        ReleaseDecisionEntry {
            package: ReleasePackageId::new(Ecosystem::Npm, "pkg-ghost").unwrap(),
            target_version: Version::semver(1, 0, 0),
            reasons: vec![ReleaseInclusionReason::Changeset],
        },
    ];
    let decision = ReleaseDecisionV1::new(entries)
        .unwrap()
        .consuming([".changeset/multi-pkg-minor.md".to_string()]);
    let decision_json = serde_json::to_string(&decision).unwrap();

    let name_status = [
        "A\t.callisto/release-decision.json".to_string(),
        "D\t.changeset/multi-pkg-minor.md".to_string(),
        "M\tpkg-a/Cargo.toml".to_string(),
        "M\tpkg-a/CHANGELOG.md".to_string(),
    ]
    .join("\n");

    let runner = CountingBatchRunner {
        release_commit: release_commit_sha.clone(),
        parent: parent_sha,
        decision_json,
        name_status,
        blobs,
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    };
    let workspace = fixture_workspace(&runner, packages);

    let release_commit = CommitSha::parse(&release_commit_sha).unwrap();
    let decision_path = std::path::Path::new(".callisto/release-decision.json");
    let err = derive_release_commit_decision(&workspace, &release_commit, decision_path).unwrap_err();

    match err {
        GraphError::ReleaseCommitVerificationFailed { commit, reason } => {
            assert_eq!(commit, release_commit);
            assert_eq!(reason, CommitVerificationFailure::ClaimedPackageNotObserved);
        }
        other => panic!("expected ReleaseCommitVerificationFailed{{ClaimedPackageNotObserved}}, got {other:?}"),
    }
}

/// A plan bumping exactly `package_name` (a `cargo:` package), so
/// `derive_release_decision` produces a real, non-empty roster instead
/// of failing on `ReleaseDecisionError::EmptyRoster` before the
/// selection-validation logic under test ever runs.
/// Fixed groups version in lockstep: narrowing to one member must keep its
/// siblings, or a sibling's release artifact fails ArtifactSlotOutsideDecision
/// and a bumped sibling is left unpublished (the 0.6-0.7 failure shape).
#[test]
fn selecting_one_fixed_group_member_retains_its_lockstep_siblings() {
    let runner = CountingBatchRunner {
        release_commit: "a".repeat(40),
        parent: "b".repeat(40),
        decision_json: String::new(),
        name_status: String::new(),
        blobs: std::collections::BTreeMap::new(),
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    };
    let mut workspace = fixture_workspace(
        &runner,
        vec![
            publishing_cargo_package("cli"),
            cargo_package("plugin"),
            cargo_package("other"),
        ],
    );
    let group = callisto_model::GroupName("workspace".to_string());
    for name in ["cli", "plugin"] {
        workspace.config.groups.fixed_of.insert(
            callisto_model::PackageId::parse(&format!("cargo:{name}")).unwrap(),
            group.clone(),
        );
    }
    let bump = |name: &str, reason: BumpReason| crate::PlannedBump {
        package: callisto_model::PackageId::parse(&format!("cargo:{name}")).unwrap(),
        from: Version::semver(1, 0, 0),
        to: Version::semver(1, 1, 0),
        severity: callisto_model::Severity::Minor,
        governed_by: None,
        trigger: Some(reason),
        writes: vec![],
    };
    let plan = VersionPlan {
        bumps: vec![
            bump("cli", BumpReason::Changeset { changesets: vec![] }),
            bump("plugin", BumpReason::FixedGroupUnion { group: group.clone() }),
            bump("other", BumpReason::Changeset { changesets: vec![] }),
        ],
        ..Default::default()
    };
    let cli = ReleasePackageId::new(Ecosystem::Cargo, "cli").unwrap();

    let decision = derive_selected_release_decision(&workspace, &plan, &[cli]).unwrap();

    let released: Vec<String> = decision.entries().iter().map(|e| e.package.to_string()).collect();
    assert!(
        released.iter().any(|p| p.ends_with("plugin")),
        "fixed sibling dropped: {released:?}"
    );
    assert!(
        !released.iter().any(|p| p.ends_with("other")),
        "unrelated package kept: {released:?}"
    );
}

fn plan_bumping(package_name: &str) -> VersionPlan {
    VersionPlan {
        bumps: vec![crate::PlannedBump {
            package: callisto_model::PackageId::parse(&format!("cargo:{package_name}")).unwrap(),
            from: Version::semver(1, 0, 0),
            to: Version::semver(1, 1, 0),
            severity: callisto_model::Severity::Minor,
            governed_by: None,
            trigger: Some(BumpReason::Changeset { changesets: vec![] }),
            writes: vec![],
        }],
        ..Default::default()
    }
}

/// A duplicate `--package` selection must report
/// `ReleaseSelectionInvalid{reason: Duplicate}` naming the duplicated
/// package, not the fieldless `ReleaseIntentStale`.
#[test]
fn derive_selected_release_decision_reports_duplicate_selection_distinctly() {
    let package = ReleasePackageId::new(Ecosystem::Cargo, "pkg-a").unwrap();
    let runner = CountingBatchRunner {
        release_commit: "a".repeat(40),
        parent: "b".repeat(40),
        decision_json: String::new(),
        name_status: String::new(),
        blobs: std::collections::BTreeMap::new(),
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    };
    let workspace = fixture_workspace(&runner, vec![cargo_package("pkg-a")]);
    let plan = plan_bumping("pkg-a");

    let err = derive_selected_release_decision(&workspace, &plan, &[package.clone(), package.clone()]).unwrap_err();
    match err {
        GraphError::ReleaseSelectionInvalid {
            package: reported,
            reason,
        } => {
            assert_eq!(reported, package);
            assert_eq!(reason, ReleaseSelectionInvalidReason::Duplicate);
        }
        other => panic!("expected ReleaseSelectionInvalid{{Duplicate}}, got {other:?}"),
    }
}

fn empty_runner() -> CountingBatchRunner {
    CountingBatchRunner {
        release_commit: "a".repeat(40),
        parent: "b".repeat(40),
        decision_json: String::new(),
        name_status: String::new(),
        blobs: std::collections::BTreeMap::new(),
        run_calls: std::sync::Mutex::new(Vec::new()),
        batch_calls: std::sync::Mutex::new(0),
    }
}

fn selection_error(workspace_packages: Vec<Package>, bumped: &str, selection: &str) -> GraphError {
    let runner = empty_runner();
    let workspace = fixture_workspace(&runner, workspace_packages);
    let selection = ReleasePackageId::new(Ecosystem::Cargo, selection).unwrap();
    derive_selected_release_decision(&workspace, &plan_bumping(bumped), std::slice::from_ref(&selection)).unwrap_err()
}

/// A workspace package with no pending release is `NotARelease`.
#[test]
fn selection_that_is_not_a_release_candidate_reports_not_a_release() {
    let err = selection_error(
        vec![publishing_cargo_package("pkg-a"), publishing_cargo_package("pkg-b")],
        "pkg-b",
        "pkg-a",
    );
    assert!(
        matches!(
            &err,
            GraphError::ReleaseSelectionInvalid { package, reason: ReleaseSelectionInvalidReason::NotARelease }
                if package.name() == "pkg-a"
        ),
        "{err:?}"
    );
}

/// A release candidate with nothing to dispatch is `NoDispatchableTarget`.
#[test]
fn release_candidate_without_publish_target_reports_no_dispatchable_target() {
    let err = selection_error(vec![cargo_package("pkg-a")], "pkg-a", "pkg-a");
    assert!(
        matches!(
            &err,
            GraphError::ReleaseSelectionInvalid { package, reason: ReleaseSelectionInvalidReason::NoDispatchableTarget }
                if package.name() == "pkg-a"
        ),
        "{err:?}"
    );
}

/// A package that publishes nowhere is `NoDispatchableTarget` whether or not it is pending, as the local route says.
#[test]
fn unpending_selection_without_publish_target_reports_no_dispatchable_target() {
    let err = selection_error(
        vec![cargo_package("pkg-a"), publishing_cargo_package("pkg-b")],
        "pkg-b",
        "pkg-a",
    );
    assert!(
        matches!(
            &err,
            GraphError::ReleaseSelectionInvalid { package, reason: ReleaseSelectionInvalidReason::NoDispatchableTarget }
                if package.name() == "pkg-a"
        ),
        "{err:?}"
    );
}

/// Selection is by exact `ecosystem/name`; a same-named package in another
/// ecosystem, or a name absent from the workspace, never matches.
#[test]
fn selection_matches_exact_ecosystem_and_name_only() {
    let runner = empty_runner();
    let workspace = fixture_workspace(&runner, vec![publishing_cargo_package("pkg-a")]);
    for selection in [
        ReleasePackageId::new(Ecosystem::Npm, "pkg-a").unwrap(),
        ReleasePackageId::new(Ecosystem::Cargo, "pkg").unwrap(),
    ] {
        let err = derive_selected_release_decision(&workspace, &plan_bumping("pkg-a"), &[selection]).unwrap_err();
        assert!(matches!(err, GraphError::UnknownPackage { .. }), "{err:?}");
    }
    let exact = ReleasePackageId::new(Ecosystem::Cargo, "pkg-a").unwrap();
    let decision =
        derive_selected_release_decision(&workspace, &plan_bumping("pkg-a"), std::slice::from_ref(&exact)).unwrap();
    assert_eq!(decision.entries().len(), 1);
    assert_eq!(decision.entries()[0].package, exact);
}

/// A package that names its workspace with `package.workspace` can move from one workspace to another in a release
/// commit. Each commit's own workspace manifest is read from that commit, though only the package's manifest was
/// fetched up front.
#[test]
fn a_package_that_moved_between_explicit_workspaces_reads_each_commit_s_own_workspace() {
    let release = "a".repeat(40);
    let parent = "b".repeat(40);
    let member =
        |workspace: &str| format!("[package]\nname = \"p\"\nversion.workspace = true\nworkspace = \"{workspace}\"\n");
    let workspace =
        |version: &str| format!("[workspace]\nmembers = [\"../p\"]\n[workspace.package]\nversion = \"{version}\"\n");
    let blobs = std::collections::BTreeMap::from([
        ((parent.clone(), "p/Cargo.toml".to_string()), member("../old")),
        ((parent.clone(), "old/Cargo.toml".to_string()), workspace("0.3.0")),
        ((release.clone(), "p/Cargo.toml".to_string()), member("../new")),
        ((release.clone(), "new/Cargo.toml".to_string()), workspace("0.3.1")),
    ]);
    let runner = CountingBatchRunner {
        release_commit: release.clone(),
        parent: parent.clone(),
        decision_json: String::new(),
        name_status: String::new(),
        blobs,
        run_calls: Default::default(),
        batch_calls: Default::default(),
    };
    let root = std::path::Path::new("/nonexistent-test-root");
    let queries = vec![("p/Cargo.toml".to_string(), Ecosystem::Cargo)];
    let paths = ["p/Cargo.toml"];
    let versions = |commit: &str| {
        let blobs = batch_manifest_blobs_at(&runner, root, commit, &paths).unwrap();
        let commit_blobs = CommitBlobs::new(&runner, root, commit, &paths, blobs);
        resolve_batch_versions(&commit_blobs, &queries).unwrap().remove(0)
    };

    let before = versions(&parent);
    let after = versions(&release);
    assert_eq!(before.version.render().to_string(), "0.3.0");
    assert_eq!(before.authority, std::path::Path::new("old/Cargo.toml"));
    assert_eq!(after.version.render().to_string(), "0.3.1");
    assert_eq!(after.authority, std::path::Path::new("new/Cargo.toml"));
}
