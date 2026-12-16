use super::*;

#[test]
fn comments_in_callisto_toml_do_not_change_semantic_release_inputs() {
    let (dir, runner) = super::super::tests::fixture();
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let workspace = Workspace::load(root.clone(), &locator, &runner).unwrap();
    let source = super::super::capability::observe_source(
        &workspace,
        ExecutionTrustProfileV1::GitCommit,
        super::super::capability::ReleaseCheckout::Detached,
    )
    .unwrap();
    let (before_snapshot, before_operations, _, _, _) = derive_release_inputs(
        &workspace,
        &super::super::tests::decision(),
        source.clone(),
        None,
        &mut Vec::new(),
    )
    .unwrap();

    std::fs::write(
        root.join("callisto.toml"),
        "# formatting/comments are not release policy\n[[package]]\nmatch = \"cargo/release-fixture\"\npublish-to = [\"crates-io\"]\n",
    )
    .unwrap();
    let reread = Workspace::load(root, &locator, &runner).unwrap();
    let (after_snapshot, after_operations, _, _, _) =
        derive_release_inputs(&reread, &super::super::tests::decision(), source, None, &mut Vec::new()).unwrap();

    assert_eq!(before_snapshot, after_snapshot);
    assert_eq!(before_operations, after_operations);
}

/// A `[release]` with neither `forge-repository` nor a GitHub `origin` cannot plan.
#[test]
fn a_release_section_without_a_forge_destination_cannot_derive() {
    let (dir, runner) = super::super::tests::fixture();
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let clean = Workspace::load(root.clone(), &locator, &runner).unwrap();
    let source = super::super::capability::observe_source(
        &clean,
        ExecutionTrustProfileV1::GitCommit,
        super::super::capability::ReleaseCheckout::Detached,
    )
    .unwrap();
    let set_url = callisto_fixtures::git::git_command()
        .args(["remote", "set-url", "origin", "https://example.com/o/not-github.git"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(set_url.status.success());
    std::fs::write(
        root.join("callisto.toml"),
        "[release]\nproduct-package = \"cargo/release-fixture\"\n\n[[release.artifact]]\npackage = \"cargo/release-fixture\"\ntarget = \"t\"\nasset-name = \"a.tar.gz\"\n",
    )
    .unwrap();
    let workspace = Workspace::load(root, &locator, &runner).unwrap();
    let result = derive_release_inputs(
        &workspace,
        &super::super::tests::decision(),
        source,
        None,
        &mut Vec::new(),
    );
    assert!(
        matches!(result, Err(GraphError::ReleaseForgeRepositoryMissing)),
        "{:?}",
        result.map(|_| ())
    );
}

use callisto_model::{Ecosystem, NpmAccess, ReleaseDecisionEntry, ReleaseInclusionReason, VersionGrammar};

use super::super::provider::{NotesFallback, ReleaseNotes};
use super::super::tests::RealGitRunner;

fn git(root: &std::path::Path, args: &[&str]) {
    assert!(callisto_fixtures::git::git_command()
        .args(args)
        .current_dir(root)
        .status()
        .unwrap()
        .success());
}

/// A committed, detached checkout of `files` with a GitHub `origin`.
fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    callisto_fixtures::git::init_repo(dir.path());
    for args in [
        ["remote", "add", "origin", "https://github.com/example/parity.git"].as_slice(),
        ["add", "."].as_slice(),
        ["commit", "-q", "-m", "fixture"].as_slice(),
        ["checkout", "--detach", "-q", "HEAD"].as_slice(),
    ] {
        git(dir.path(), args);
    }
    dir
}

fn release(entries: &[(Ecosystem, &str, &str)]) -> ReleaseDecisionV1 {
    ReleaseDecisionV1::new(
        entries
            .iter()
            .map(|(ecosystem, name, version)| ReleaseDecisionEntry {
                package: ReleasePackageId::new(*ecosystem, name).unwrap(),
                target_version: Version::parse(version, VersionGrammar::SemVer).unwrap(),
                reasons: vec![ReleaseInclusionReason::ExplicitSelection],
            })
            .collect(),
    )
    .unwrap()
}

fn derive(dir: &tempfile::TempDir, decision: &ReleaseDecisionV1) -> Result<DerivedReleaseInputs, GraphError> {
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let workspace = Workspace::load(root, &locator, &RealGitRunner).unwrap();
    let source = super::super::capability::observe_source(
        &workspace,
        ExecutionTrustProfileV1::GitCommit,
        super::super::capability::ReleaseCheckout::Detached,
    )
    .unwrap();
    derive_release_inputs(&workspace, decision, source, None, &mut Vec::new())
}

fn registry_publish<'a>(operations: &'a [ReleaseOperation], name: &str) -> &'a ReleaseOperation {
    operations
        .iter()
        .find(|operation| {
            matches!(
                operation.id().role,
                callisto_model::ReleaseOperationRole::RegistryPublish { .. }
            ) && operation.id().package.name() == name
        })
        .unwrap_or_else(|| panic!("no registry publish for {name}"))
}

fn cargo_workspace(crates: &[(&str, &str)]) -> Vec<(String, String)> {
    let members: Vec<String> = crates.iter().map(|(name, _)| format!("\"{name}\"")).collect();
    let mut files = vec![
        (
            "Cargo.toml".to_owned(),
            format!("[workspace]\nmembers = [{}]\n", members.join(", ")),
        ),
        ("callisto.toml".to_owned(), String::new()),
    ];
    for (name, dependencies) in crates {
        files.push((
            format!("{name}/Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\n{dependencies}"),
        ));
        files[1].1.push_str(&format!(
            "[[package]]\nmatch = \"cargo/{name}\"\npublish-to = [\"crates-io\"]\n"
        ));
    }
    files
}

fn repo_of(files: &[(String, String)]) -> tempfile::TempDir {
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    repo(&files)
}

fn cargo_release(names: &[&str]) -> ReleaseDecisionV1 {
    release(
        &names
            .iter()
            .map(|name| (Ecosystem::Cargo, *name, "1.0.0"))
            .collect::<Vec<_>>(),
    )
}

/// A dev-only cycle orders instead of failing; an unrelated dev edge still orders.
#[test]
fn dev_only_cycle_is_ordered_not_a_cycle_error() {
    let dir = repo_of(&cargo_workspace(&[
        ("a", "[dev-dependencies]\nb = { path = \"../b\" }\n"),
        ("b", "[dev-dependencies]\na = { path = \"../a\" }\n"),
        ("c", "[dev-dependencies]\na = { path = \"../a\" }\n"),
    ]));
    let (_, operations, _, _, _) = derive(&dir, &cargo_release(&["a", "b", "c"])).unwrap();
    let a = registry_publish(&operations, "a").id().clone();
    let b = registry_publish(&operations, "b").id().clone();
    assert!(!registry_publish(&operations, "a").prerequisites().contains(&b));
    assert!(!registry_publish(&operations, "b").prerequisites().contains(&a));
    assert!(registry_publish(&operations, "c").prerequisites().contains(&a));
}

/// A runtime cycle still fails, even with dev edges alongside it.
#[test]
fn runtime_cycle_still_fails_with_a_cycle_error() {
    let dir = repo_of(&cargo_workspace(&[
        (
            "a",
            "[dependencies]\nb = { path = \"../b\" }\n[dev-dependencies]\nc = { path = \"../c\" }\n",
        ),
        ("b", "[dependencies]\na = { path = \"../a\" }\n"),
        ("c", "[dev-dependencies]\na = { path = \"../a\" }\n"),
    ]));
    let error = derive(&dir, &cargo_release(&["a", "b", "c"])).unwrap_err();
    assert!(matches!(error, GraphError::Cycle { .. }), "{error:?}");
}

/// In a runtime+dev cycle only the dev edge is excluded; the runtime edge orders.
#[test]
fn mixed_cycle_excludes_only_the_dev_edge() {
    let dir = repo_of(&cargo_workspace(&[
        ("a", "[dependencies]\nb = { path = \"../b\" }\n"),
        ("b", "[dev-dependencies]\na = { path = \"../a\" }\n"),
    ]));
    let (_, operations, _, _, _) = derive(&dir, &cargo_release(&["a", "b"])).unwrap();
    let a = registry_publish(&operations, "a").id().clone();
    let b = registry_publish(&operations, "b").id().clone();
    assert!(registry_publish(&operations, "a").prerequisites().contains(&b));
    assert!(!registry_publish(&operations, "b").prerequisites().contains(&a));
}

/// Exactly one package input per decision entry; unselected packages never appear.
#[test]
fn derivation_neither_adds_nor_drops_selected_packages() {
    let dir = repo_of(&cargo_workspace(&[
        ("a", "[dependencies]\nb = { path = \"../b\" }\n"),
        ("b", ""),
        ("c", ""),
    ]));
    // `b` is already released, so selecting `a` alone is valid.
    git(dir.path(), &["tag", "b@1.0.0"]);
    for names in [vec!["a"], vec!["a", "c"], vec!["a", "b", "c"]] {
        let decision = cargo_release(&names);
        let (snapshot, operations, _, _, _) = derive(&dir, &decision).unwrap();
        let derived: Vec<_> = snapshot.packages().iter().map(|input| input.package.clone()).collect();
        let decided: Vec<_> = decision.entries().iter().map(|entry| entry.package.clone()).collect();
        assert_eq!(derived, decided);
        assert!(operations
            .iter()
            .all(|operation| decided.contains(&operation.id().package)));
    }
}

/// An unreleased runtime, optional, or peer dependency must be selected with its dependent.
#[test]
fn unselected_unreleased_workspace_dependency_is_rejected() {
    let dir = repo_of(&cargo_workspace(&[
        ("a", "[dependencies]\nb = { path = \"../b\" }\n"),
        ("b", ""),
        ("c", "[dev-dependencies]\nb = { path = \"../b\" }\n"),
    ]));
    let error = derive(&dir, &cargo_release(&["a"])).unwrap_err();
    assert!(
        matches!(
            &error,
            GraphError::ReleaseSelectionInvalid {
                package,
                reason: ReleaseSelectionInvalidReason::DependencyNotSelected,
            } if package.name() == "b"
        ),
        "{error:?}"
    );
    assert!(error.to_string().contains("`cargo/b`"), "{error}");
    derive(&dir, &cargo_release(&["a", "b"])).unwrap();
    derive(&dir, &cargo_release(&["c"])).expect("a dev edge never requires selection");

    let peer = repo(&[
        ("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n"),
        ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
        (
            "packages/plugin/package.json",
            r#"{"name":"plugin","version":"1.0.0","peerDependencies":{"host":"1.0.0"}}"#,
        ),
        ("packages/host/package.json", r#"{"name":"host","version":"1.0.0"}"#),
        ("callisto.toml", ""),
    ]);
    assert!(matches!(
        derive(&peer, &release(&[(Ecosystem::Npm, "plugin", "1.0.0")])).unwrap_err(),
        GraphError::ReleaseSelectionInvalid {
            reason: ReleaseSelectionInvalidReason::DependencyNotSelected,
            ..
        }
    ));
    git(peer.path(), &["tag", "host@1.0.0"]);
    derive(&peer, &release(&[(Ecosystem::Npm, "plugin", "1.0.0")])).unwrap();
}

fn npm_platform_repo(tag_platform: bool) -> tempfile::TempDir {
    let dir = repo(&[
        ("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n"),
        ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
        (
            "packages/main/package.json",
            r#"{"name":"main","version":"1.0.0","dependencies":{"plat":"1.0.0"}}"#,
        ),
        (
            "packages/plat/package.json",
            r#"{"name":"plat","version":"1.0.0","os":["darwin"],"cpu":["arm64"]}"#,
        ),
        ("callisto.toml", ""),
    ]);
    if tag_platform {
        git(dir.path(), &["tag", "plat@1.0.0"]);
    }
    dir
}

/// An unreleased standalone platform dependency must be selected with its npm owner.
#[test]
fn unselected_unreleased_platform_dependency_is_rejected() {
    let dir = npm_platform_repo(false);
    let error = derive(&dir, &release(&[(Ecosystem::Npm, "main", "1.0.0")])).unwrap_err();
    assert!(
        matches!(
            &error,
            GraphError::ReleaseSelectionInvalid {
                package,
                reason: ReleaseSelectionInvalidReason::DependencyNotSelected,
            } if package.name() == "plat"
        ),
        "{error:?}"
    );
    derive(
        &dir,
        &release(&[(Ecosystem::Npm, "main", "1.0.0"), (Ecosystem::Npm, "plat", "1.0.0")]),
    )
    .unwrap();
}

/// An already-released platform dependency need not be selected.
#[test]
fn released_platform_dependency_need_not_be_selected() {
    let dir = npm_platform_repo(true);
    let (snapshot, _, _, _, _) = derive(&dir, &release(&[(Ecosystem::Npm, "main", "1.0.0")])).unwrap();
    assert_eq!(snapshot.packages().len(), 1);
}

fn npm_registry_repo(registry: &str) -> tempfile::TempDir {
    repo(&[
        (
            "package.json",
            &format!(r#"{{"name":"lib","version":"1.0.0","publishConfig":{{"registry":"{registry}"}}}}"#),
        ),
        (
            "callisto.toml",
            "[registries.corp]\nkind = \"npm\"\nurl = \"https://npm.corp.example/\"\n",
        ),
    ])
}

/// A `publishConfig.registry` not configured in `[registries]` is untrusted.
#[test]
fn unapproved_npm_registry_override_is_rejected() {
    let dir = npm_registry_repo("https://npm.evil.example/");
    let error = derive(&dir, &release(&[(Ecosystem::Npm, "lib", "1.0.0")])).unwrap_err();
    assert!(matches!(error, GraphError::UntrustedNpmRegistry { .. }), "{error:?}");
    let approved = npm_registry_repo("https://npm.corp.example/");
    derive(&approved, &release(&[(Ecosystem::Npm, "lib", "1.0.0")])).unwrap();
}

/// A cleartext override fails the scheme check before host matching.
#[test]
fn non_https_npm_registry_override_is_unsafe_even_on_an_approved_host() {
    let dir = npm_registry_repo("http://npm.corp.example/");
    let error = derive(&dir, &release(&[(Ecosystem::Npm, "lib", "1.0.0")])).unwrap_err();
    assert!(matches!(error, GraphError::UnsafeRegistryBinding { .. }), "{error:?}");
}

/// A scoped npm package without explicit access publishes public, for the
/// owner and its platform prerequisites, and the defaulted value is fingerprinted.
#[test]
fn scoped_npm_package_defaults_to_public_access() {
    let dir = repo(&[
        ("package.json", r#"{"name":"@s/lib","version":"1.0.0"}"#),
        ("callisto.toml", ""),
    ]);
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let workspace = Workspace::load(root, &locator, &RealGitRunner).unwrap();
    let source = super::super::capability::observe_source(
        &workspace,
        ExecutionTrustProfileV1::GitCommit,
        super::super::capability::ReleaseCheckout::Detached,
    )
    .unwrap();
    let (_, _, prepared, _, _) = derive_release_inputs(
        &workspace,
        &release(&[(Ecosystem::Npm, "@s/lib", "1.0.0")]),
        source,
        None,
        &mut Vec::new(),
    )
    .unwrap();
    let access: Vec<_> = prepared
        .values()
        .filter_map(|operation| match operation {
            PreparedOperation::RegistryPublish(publish) => Some(publish.npm_access),
            _ => None,
        })
        .collect();
    assert_eq!(access, vec![Some(NpmAccess::Public)]);

    let package = callisto_model::PackageId::parse("lib").unwrap();
    let fingerprint = |name: &str, access| {
        target_fingerprint(
            &workspace,
            &package,
            name,
            &PublishTarget::Npm { registry: None, access },
        )
        .unwrap()
    };
    assert_eq!(
        fingerprint("@s/lib", None),
        fingerprint("@s/lib", Some(NpmAccess::Public))
    );
    assert_ne!(fingerprint("lib", None), fingerprint("lib", Some(NpmAccess::Public)));
}

fn forge_notes(prepared: &BTreeMap<ReleaseOperationId, PreparedOperation>) -> ReleaseNotes {
    prepared
        .values()
        .find_map(|operation| match operation {
            PreparedOperation::ForgeRelease(forge) => Some(forge.notes.clone()),
            _ => None,
        })
        .expect("a forge release operation")
}

/// The forge release carries the changelog section, and the notes stay
/// out of the intent: changing them changes neither snapshot nor operations.
#[test]
fn forge_release_notes_come_from_the_changelog_and_do_not_affect_the_intent() {
    let dir = repo(&[
        (
            "Cargo.toml",
            "[package]\nname = \"core\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        ("CHANGELOG.md", "# core\n\n## 1.0.0\n\n- fixed a bug\n"),
        (
            "callisto.toml",
            "[[package]]\nmatch = \"cargo/core\"\npublish-to = [\"github-release\"]\nchangelog = \"CHANGELOG.md\"\n",
        ),
    ]);
    let decision = cargo_release(&["core"]);
    let (snapshot, operations, prepared, _, _) = derive(&dir, &decision).unwrap();
    assert_eq!(
        forge_notes(&prepared),
        ReleaseNotes::Section("- fixed a bug".to_owned())
    );

    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let workspace = Workspace::load(root, &locator, &RealGitRunner).unwrap();
    let source = super::super::capability::observe_source(
        &workspace,
        ExecutionTrustProfileV1::GitCommit,
        super::super::capability::ReleaseCheckout::Detached,
    )
    .unwrap();
    std::fs::write(dir.path().join("CHANGELOG.md"), "# core\n\n## 1.0.0\n\n").unwrap();
    let (after_snapshot, after_operations, after_prepared, _, _) =
        derive_release_inputs(&workspace, &decision, source, None, &mut Vec::new()).unwrap();
    assert_eq!(
        forge_notes(&after_prepared),
        ReleaseNotes::Generated {
            reason: NotesFallback::SectionEmpty
        }
    );
    assert_eq!(snapshot, after_snapshot);
    assert_eq!(operations, after_operations);
}

/// core owns the GitHub release of a fixed group; the change was recorded against `other`, so the notes carry it.
#[test]
fn a_fixed_group_release_carries_the_entries_recorded_against_its_other_members() {
    let dir = repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"core\", \"other\"]\n"),
        (
            "core/Cargo.toml",
            "[package]\nname = \"core\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        (
            "other/Cargo.toml",
            "[package]\nname = \"other\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        (
            "core/CHANGELOG.md",
            "# core\n\n## 1.0.0\n\n- Released together with the `lockstep` fixed group.\n",
        ),
        ("other/CHANGELOG.md", "# other\n\n## 1.0.0\n\n- A feature in other.\n"),
        (
            "callisto.toml",
            "[[package]]\nmatch = \"cargo/core\"\npublish-to = [\"github-release\"]\nchangelog = \"CHANGELOG.md\"\n\n\
                 [[package]]\nmatch = \"cargo/other\"\nchangelog = \"CHANGELOG.md\"\n\n\
                 [[fixed-group]]\nname = \"lockstep\"\nmembers = [\"cargo/core\", \"cargo/other\"]\n",
        ),
    ]);
    let decision = cargo_release(&["core", "other"]);

    let (_, _, prepared, _, _) = derive(&dir, &decision).unwrap();

    assert_eq!(
        forge_notes(&prepared),
        ReleaseNotes::Section("- `cargo/other`: A feature in other.".to_owned())
    );
}

/// core publishes to github-release; plugin owns one `[[release.artifact]]` slot on core's release.
fn product_and_plugin_repo(core_version: &str, plugin_version: &str) -> tempfile::TempDir {
    repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"core\", \"plugin\"]\n"),
        (
            "core/Cargo.toml",
            &format!("[package]\nname = \"core\"\nversion = \"{core_version}\"\nedition = \"2021\"\n"),
        ),
        (
            "plugin/Cargo.toml",
            &format!("[package]\nname = \"plugin\"\nversion = \"{plugin_version}\"\nedition = \"2021\"\n"),
        ),
        (
            "callisto.toml",
            "[release]\nproduct-package = \"cargo/core\"\nforge-repository = \"example/parity\"\n\n\
                 [[release.artifact]]\npackage = \"cargo/plugin\"\ntarget = \"t\"\nasset-name = \"a.tar.gz\"\n\n\
                 [[package]]\nmatch = \"cargo/core\"\npublish-to = [\"github-release\"]\n\n\
                 [[package]]\nmatch = \"cargo/plugin\"\npublish-to = [\"crates-io\"]\n",
        ),
    ])
}

/// Same derivation as `derive`, but with the `ArtifactBuildPolicy` a real release run would build.
fn derive_with_artifact_policy(
    dir: &tempfile::TempDir,
    decision: &ReleaseDecisionV1,
) -> Result<(DerivedReleaseInputs, Vec<Diagnostic>), GraphError> {
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let workspace = Workspace::load(root, &locator, &RealGitRunner).unwrap();
    let source = super::super::capability::observe_source(
        &workspace,
        ExecutionTrustProfileV1::GitCommit,
        super::super::capability::ReleaseCheckout::Detached,
    )
    .unwrap();
    let sha = match &source {
        SourceIdentity::GitCommit { sha } => sha.clone(),
        SourceIdentity::HermeticContent { .. } => unreachable!("fixture always observes a git commit"),
    };
    let policy = ArtifactBuildPolicy {
        repository: workspace
            .config
            .product_release
            .as_ref()
            .unwrap()
            .forge_repository
            .clone()
            .unwrap(),
        workflow_path: callisto_model::RELEASE_COORDINATOR_WORKFLOW_PATH.to_owned(),
        workflow_commit: sha,
    };
    let mut diagnostics = Vec::new();
    let inputs = derive_release_inputs(&workspace, decision, source, Some(&policy), &mut diagnostics)?;
    Ok((inputs, diagnostics))
}

fn artifact_upload(prepared: &BTreeMap<ReleaseOperationId, PreparedOperation>) -> &ArtifactUploadOperation {
    prepared
        .values()
        .find_map(|op| match op {
            PreparedOperation::ArtifactUpload(upload) => Some(upload),
            _ => None,
        })
        .expect("no artifact upload operation was prepared")
}

fn forge_publish_operation<'a>(operations: &'a [ReleaseOperation], package: &str) -> &'a ReleaseOperation {
    operations
        .iter()
        .find(|operation| {
            matches!(operation.id().role, callisto_model::ReleaseOperationRole::ForgePublish)
                && operation.id().package.name() == package
        })
        .unwrap_or_else(|| panic!("no forge publish for {package}"))
}

/// A slot owned by a different package than the product must still gate the product's forge-publish.
#[test]
fn plugin_owned_artifact_gates_product_forge_publish() {
    let dir = product_and_plugin_repo("1.0.0", "2.0.0");
    let decision = cargo_release(&["core", "plugin"]);
    let ((_, operations, prepared, _, slots), _) = derive_with_artifact_policy(&dir, &decision).unwrap();
    assert_eq!(slots.len(), 1, "one configured artifact slot");

    let upload_id = prepared
        .iter()
        .find_map(|(id, op)| matches!(op, PreparedOperation::ArtifactUpload(_)).then(|| id.clone()))
        .expect("an artifact upload operation was prepared");

    let core_publish = forge_publish_operation(&operations, "core");
    assert!(
        core_publish.prerequisites().contains(&upload_id),
        "core's forge-publish must depend on plugin's artifact upload, not just its own forge-release; \
             prerequisites were {:?}",
        core_publish.prerequisites()
    );
}

/// The announcement must not precede the registry publish of the package whose asset the release carries.
#[test]
fn a_product_announcement_waits_for_the_tag_of_the_package_whose_asset_it_carries() {
    let dir = product_and_plugin_repo("1.0.0", "2.0.0");
    let decision = cargo_release(&["core", "plugin"]);
    let ((_, operations, _, _, _), _) = derive_with_artifact_policy(&dir, &decision).unwrap();

    let plugin_tag = operations
        .iter()
        .find(|operation| {
            matches!(operation.id().role, callisto_model::ReleaseOperationRole::Tag)
                && operation.id().package.name() == "plugin"
        })
        .expect("the plugin has a tag operation");
    let core_publish = forge_publish_operation(&operations, "core");
    assert!(
        core_publish.prerequisites().contains(plugin_tag.id()),
        "core's announcement must wait for plugin's tag, which follows plugin's registry publish; \
             prerequisites were {:?}",
        core_publish.prerequisites()
    );
}

/// The product's release stability must set the upload's prerelease flag, not the owning package's, or
/// `forge.rs::publish` rejects the mismatch (E167).
#[test]
fn artifact_upload_prerelease_flag_follows_the_product_not_the_owner() {
    let dir = product_and_plugin_repo("1.0.0", "2.0.0-beta.1");
    // `cargo_release` targets every package at 1.0.0; build the decision directly for plugin's own version.
    let decision = release(&[
        (Ecosystem::Cargo, "core", "1.0.0"),
        (Ecosystem::Cargo, "plugin", "2.0.0-beta.1"),
    ]);
    let ((_, _, prepared, _, _), _) = derive_with_artifact_policy(&dir, &decision).unwrap();
    let upload = artifact_upload(&prepared);
    assert!(
        !upload.prerelease,
        "core (the product) released 1.0.0, a stable version, so its artifact upload must not be \
             flagged prerelease even though plugin (the asset's owner) released a prerelease version"
    );
}

/// Derivation must still succeed without registering a dangling slot, and must report the
/// condition as a diagnostic (reaching `--format json`) rather than only an `eprintln!`.
#[test]
fn owner_selected_without_product_derives_no_slot_and_diagnoses_it() {
    let dir = product_and_plugin_repo("1.0.0", "2.0.0");
    let decision = cargo_release(&["plugin"]);
    let ((_, _, prepared, _, slots), diagnostics) = derive_with_artifact_policy(&dir, &decision).unwrap();
    assert!(
        slots.is_empty(),
        "no slot should be derived when the product isn't released"
    );
    assert!(
        !prepared
            .values()
            .any(|op| matches!(op, PreparedOperation::ArtifactUpload(_))),
        "no artifact upload operation should be prepared when the product isn't released"
    );
    assert_eq!(diagnostics.len(), 1, "got: {diagnostics:?}");
    assert_eq!(diagnostics[0].code, DiagnosticCode::ProductArtifactOwnerWithoutProduct);
    assert_eq!(diagnostics[0].severity, DiagnosticSeverity::Warning);
}

/// Unit coverage for the diagnostic's message text and package field.
#[test]
fn unreleased_product_artifact_diagnostic_names_owner_product_and_asset() {
    let product = callisto_model::PackageId::parse("cargo/core").unwrap();
    let artifact = crate::config::resolve::ProductArtifactConfig {
        package: callisto_model::PackageId::parse("cargo/plugin").unwrap(),
        target: "t".to_owned(),
        asset_name: "a.tar.gz".to_owned(),
    };
    let owner = ReleasePackageId::new(Ecosystem::Cargo, "plugin").unwrap();
    let diagnostic = unreleased_product_artifact_diagnostic(&product, &artifact, &owner);
    assert_eq!(
        diagnostic.message,
        "cargo/plugin is selected but product `cargo/core` is not; its `a.tar.gz` asset will not be uploaded"
    );
    assert_eq!(
        diagnostic.package,
        callisto_model::PackageId::parse("cargo/plugin").ok()
    );
}

/// Everything derivation produces, rendered stably: the intent digest covers the operations, so
/// their identities, order and prerequisites must not move. Commit hashes and the checkout
/// path are redacted.
fn derived_text(dir: &tempfile::TempDir, decision: &ReleaseDecisionV1, artifact_policy: bool) -> String {
    let (snapshot, operations, prepared, _, slots) = if artifact_policy {
        derive_with_artifact_policy(dir, decision).unwrap().0
    } else {
        derive(dir, decision).unwrap()
    };
    let text = format!(
        "packages:\n{:#?}\n\noperations:\n{:#?}\n\nprepared:\n{prepared:#?}\n\nslots:\n{slots:#?}\n",
        snapshot.packages(),
        operations
    );
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let text = text.replace(root.to_str().unwrap(), "<root>");
    let mut redacted = String::with_capacity(text.len());
    let mut run = String::new();
    for character in text.chars().chain(std::iter::once('\0')) {
        if character.is_ascii_hexdigit() {
            run.push(character);
            continue;
        }
        redacted.push_str(if run.len() == 40 { "<commit>" } else { &run });
        run.clear();
        if character != '\0' {
            redacted.push(character);
        }
    }
    redacted
}

#[test]
fn a_decision_entry_the_workspace_does_not_contain_is_not_selected() {
    let dir = repo_of(&cargo_workspace(&[("a", "")]));
    let error = derive(&dir, &cargo_release(&["a", "ghost"])).unwrap_err();
    assert!(
        matches!(&error, GraphError::ReleasePackageNotSelected { package } if package.name() == "ghost"),
        "{error:?}"
    );
}

#[test]
fn a_product_without_its_artifact_owner_cannot_derive_slots() {
    let dir = product_and_plugin_repo("1.0.0", "2.0.0");
    let error = derive_with_artifact_policy(&dir, &cargo_release(&["core"])).unwrap_err();
    assert!(
        matches!(&error, GraphError::ReleaseArtifactOwnerNotReleased { asset, .. } if asset == "a.tar.gz"),
        "{error:?}"
    );
}

#[test]
fn an_artifact_policy_for_another_repository_than_origin_is_refused() {
    let dir = product_and_plugin_repo("1.0.0", "2.0.0");
    let config = std::fs::read_to_string(dir.path().join("callisto.toml")).unwrap();
    std::fs::write(
        dir.path().join("callisto.toml"),
        config.replace("example/parity", "example/elsewhere"),
    )
    .unwrap();
    git(dir.path(), &["commit", "-qam", "retarget the forge"]);
    let error = derive_with_artifact_policy(&dir, &cargo_release(&["core", "plugin"])).unwrap_err();
    assert!(
        matches!(error, GraphError::ReleaseArtifactRepositoryMismatch { .. }),
        "{error:?}"
    );
}

#[test]
fn a_prerelease_publishes_under_the_tag_its_first_identifier_names() {
    let tag = |raw: &str| npm_dist_tag(&Version::parse(raw, VersionGrammar::SemVer).unwrap());
    assert_eq!(tag("1.0.0"), None);
    assert_eq!(tag("1.0.0-beta.2").as_deref(), Some("beta"));
    assert_eq!(tag("1.0.0-RC.1").as_deref(), Some("rc"));
    assert_eq!(tag("1.0.0-alpha-3").as_deref(), Some("alpha"));
    assert_eq!(tag("2.0.0-next.0").as_deref(), Some("next"));
    assert_eq!(tag("1.0.0-0").as_deref(), Some("next"));
    assert_eq!(tag("1.0.0-latest.1").as_deref(), Some("next"));
}

#[test]
fn a_snapshot_version_is_never_selected_for_release() {
    let dir = repo(&[
        ("package.json", r#"{"name":"lib","version":"0.0.0-pre-abc1234"}"#),
        ("callisto.toml", ""),
    ]);
    let error = derive(&dir, &release(&[(Ecosystem::Npm, "lib", "0.0.0-pre-abc1234")])).unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::ReleaseSelectionInvalid {
                reason: ReleaseSelectionInvalidReason::SnapshotVersion,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn two_targets_for_one_registry_are_a_duplicate() {
    let mut files = cargo_workspace(&[("a", "")]);
    files[1].1 = "[[package]]\nmatch = \"cargo/a\"\npublish-to = [\"crates-io\", \"crates-io\"]\n".to_owned();
    let dir = repo_of(&files);
    let error = derive(&dir, &cargo_release(&["a"])).unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::ReleaseSelectionInvalid {
                reason: ReleaseSelectionInvalidReason::DuplicateRegistryTarget,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn derived_cargo_chain_is_pinned() {
    let dir = repo_of(&cargo_workspace(&[
        ("a", "[dependencies]\nb = { path = \"../b\" }\n"),
        ("b", ""),
        ("c", "[dev-dependencies]\na = { path = \"../a\" }\n"),
    ]));
    insta::assert_snapshot!(derived_text(&dir, &cargo_release(&["a", "b", "c"]), false));
}

#[test]
fn derived_product_release_with_a_plugin_artifact_is_pinned() {
    let dir = product_and_plugin_repo("1.0.0", "2.0.0");
    insta::assert_snapshot!(derived_text(&dir, &cargo_release(&["core", "plugin"]), true));
}

#[test]
fn derived_npm_owner_with_a_platform_package_is_pinned() {
    let dir = repo(&[
        ("pnpm-workspace.yaml", "packages:\n  - \"packages/*\"\n"),
        ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
        (
            "packages/cli/package.json",
            r#"{"name":"@s/cli","version":"0.1.0","publishConfig":{"access":"public"},"optionalDependencies":{"@s/cli-darwin-arm64":"0.1.0","@s/cli-linux-x64-gnu":"0.1.0"}}"#,
        ),
        (
            "packages/cli/npm/darwin-arm64/package.json",
            r#"{"name":"@s/cli-darwin-arm64","version":"0.1.0","os":["darwin"],"cpu":["arm64"]}"#,
        ),
        (
            "packages/cli/npm/linux-x64-gnu/package.json",
            r#"{"name":"@s/cli-linux-x64-gnu","version":"0.1.0","os":["linux"],"cpu":["x64"]}"#,
        ),
        ("callisto.toml", ""),
    ]);
    let decision = release(&[(Ecosystem::Npm, "@s/cli", "0.1.0")]);
    insta::assert_snapshot!(derived_text(&dir, &decision, false));
}

#[test]
fn derived_scoped_npm_prerelease_is_pinned() {
    let dir = repo(&[
        ("package.json", r#"{"name":"@s/lib","version":"1.0.0-beta.1"}"#),
        ("callisto.toml", ""),
    ]);
    insta::assert_snapshot!(derived_text(
        &dir,
        &release(&[(Ecosystem::Npm, "@s/lib", "1.0.0-beta.1")]),
        false
    ));
}

/// One directory with both a Cargo and an npm manifest, released to both registries and the forge.
fn dual_owner_repo() -> tempfile::TempDir {
    repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"dual\"]\n"),
        (
            "dual/Cargo.toml",
            "[package]\nname = \"dual\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        ("dual/package.json", r#"{"name":"dual","version":"1.0.0"}"#),
        (
            "callisto.toml",
            "[[package]]\nmatch = \"cargo/dual\"\npublish-to = [\"crates-io\", \"npm\", \"github-release\"]\n",
        ),
    ])
}

fn dual_owner_decision() -> ReleaseDecisionV1 {
    release(&[(Ecosystem::Cargo, "dual", "1.0.0"), (Ecosystem::Npm, "dual", "1.0.0")])
}

/// The dual owner's operations are shared between its two registry publishes.
#[test]
fn derived_dual_cargo_and_npm_owner_is_pinned() {
    let dir = dual_owner_repo();
    insta::assert_snapshot!(derived_text(&dir, &dual_owner_decision(), false));
}

/// A dependent waits only for the dependency's distribution it declares: a Cargo dependent for the crate and an
/// npm dependent for the npm package, so one ecosystem's failed publish does not hold the other's dependents.
#[test]
fn a_dependent_waits_only_for_the_distribution_it_depends_on() {
    use callisto_model::ReleaseOperationRole::RegistryPublish;

    let dir = repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"dual\", \"rs\"]\nresolver = \"2\"\n"),
        (
            "dual/Cargo.toml",
            "[package]\nname = \"dual\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        ("dual/package.json", r#"{"name":"dual","version":"1.0.0"}"#),
        (
            "rs/Cargo.toml",
            "[package]\nname = \"rs\"\nversion = \"1.0.0\"\nedition = \"2021\"\n[dependencies]\ndual = { path = \"../dual\", version = \"1.0.0\" }\n",
        ),
        (
            "package.json",
            r#"{"name":"root","private":true,"workspaces":["dual","web"]}"#,
        ),
        (
            "web/package.json",
            r#"{"name":"web","version":"1.0.0","dependencies":{"dual":"^1.0.0"}}"#,
        ),
        (
            "callisto.toml",
            "[[package]]\nmatch = \"cargo/dual\"\npublish-to = [\"crates-io\", \"npm\"]\n\n[[package]]\nmatch = \"cargo/rs\"\npublish-to = [\"crates-io\"]\n\n[[package]]\nmatch = \"cargo/web\"\npublish-to = [\"npm\"]\n",
        ),
    ]);
    let decision = release(&[
        (Ecosystem::Cargo, "dual", "1.0.0"),
        (Ecosystem::Npm, "dual", "1.0.0"),
        (Ecosystem::Cargo, "rs", "1.0.0"),
        (Ecosystem::Npm, "web", "1.0.0"),
    ]);
    let (_, operations, _, _, _) = derive(&dir, &decision).unwrap();
    let waits_for = |ecosystem, name: &str| -> Vec<(Ecosystem, String)> {
        operations
            .iter()
            .find(|operation| {
                matches!(operation.id().role, RegistryPublish { .. })
                    && operation.id().package.ecosystem() == ecosystem
                    && operation.id().package.name() == name
            })
            .unwrap_or_else(|| panic!("no {ecosystem:?} publish of {name}"))
            .prerequisites()
            .iter()
            .map(|id| (id.package.ecosystem(), id.package.name().to_string()))
            .collect()
    };

    assert_eq!(
        waits_for(Ecosystem::Cargo, "rs"),
        [(Ecosystem::Cargo, "dual".to_string())]
    );
    assert_eq!(waits_for(Ecosystem::Npm, "web"), [(Ecosystem::Npm, "dual".to_string())]);
}

/// A dual dependent's native dependency orders only its distribution in that ecosystem: a Cargo-only edge holds the
/// crate, never the npm package, and an npm-only edge the reverse.
#[test]
fn a_dual_dependents_native_edge_orders_only_its_own_distribution() {
    use callisto_model::ReleaseOperationRole::RegistryPublish;

    let dir = repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"lib\", \"rsdep\", \"jsdep\"]\nresolver = \"2\"\n"),
        ("package.json", r#"{"name":"root","private":true,"workspaces":["lib","rsdep","jsdep"]}"#),
        (
            "lib/Cargo.toml",
            "[package]\nname = \"lib\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        ("lib/package.json", r#"{"name":"lib","version":"1.0.0"}"#),
        (
            "rsdep/Cargo.toml",
            "[package]\nname = \"rsdep\"\nversion = \"1.0.0\"\nedition = \"2021\"\n[dependencies]\nlib = { path = \"../lib\", version = \"1.0.0\" }\n",
        ),
        ("rsdep/package.json", r#"{"name":"rsdep","version":"1.0.0"}"#),
        (
            "jsdep/Cargo.toml",
            "[package]\nname = \"jsdep\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        (
            "jsdep/package.json",
            r#"{"name":"jsdep","version":"1.0.0","dependencies":{"lib":"^1.0.0"}}"#,
        ),
        (
            "callisto.toml",
            "[[package]]\nmatch = \"cargo/*\"\npublish-to = [\"crates-io\", \"npm\"]\n",
        ),
    ]);
    let decision = release(&[
        (Ecosystem::Cargo, "lib", "1.0.0"),
        (Ecosystem::Npm, "lib", "1.0.0"),
        (Ecosystem::Cargo, "rsdep", "1.0.0"),
        (Ecosystem::Npm, "rsdep", "1.0.0"),
        (Ecosystem::Cargo, "jsdep", "1.0.0"),
        (Ecosystem::Npm, "jsdep", "1.0.0"),
    ]);
    let (_, operations, _, _, _) = derive(&dir, &decision).unwrap();
    let waits_for = |ecosystem, name: &str| -> Vec<(Ecosystem, String)> {
        operations
            .iter()
            .find(|operation| {
                matches!(operation.id().role, RegistryPublish { .. })
                    && operation.id().package.ecosystem() == ecosystem
                    && operation.id().package.name() == name
            })
            .unwrap_or_else(|| panic!("no {ecosystem:?} publish of {name}"))
            .prerequisites()
            .iter()
            .map(|id| (id.package.ecosystem(), id.package.name().to_string()))
            .collect()
    };

    assert_eq!(
        waits_for(Ecosystem::Cargo, "rsdep"),
        [(Ecosystem::Cargo, "lib".to_string())]
    );
    assert_eq!(waits_for(Ecosystem::Npm, "rsdep"), []);
    assert_eq!(
        waits_for(Ecosystem::Npm, "jsdep"),
        [(Ecosystem::Npm, "lib".to_string())]
    );
    assert_eq!(waits_for(Ecosystem::Cargo, "jsdep"), []);
}

/// Two dual packages whose manifests: `a_cargo`/`b_cargo` are the Cargo dependency tables and `a_npm`/`b_npm` the
/// npm `dependencies` objects, each naming the other package or nothing.
fn dual_pair_repo(a_cargo: &str, b_cargo: &str, a_npm: &str, b_npm: &str) -> tempfile::TempDir {
    dual_pair_repo_to([r#""crates-io", "npm""#; 2], a_cargo, b_cargo, a_npm, b_npm)
}

/// [`dual_pair_repo`] whose owners `a` and `b` publish to `targets`.
fn dual_pair_repo_to(targets: [&str; 2], a_cargo: &str, b_cargo: &str, a_npm: &str, b_npm: &str) -> tempfile::TempDir {
    let cargo = |name: &str, table: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\ndescription = \"x\"\nlicense = \"MIT\"\n{table}")
    };
    let npm = |name: &str, dependencies: &str| {
        format!(r#"{{"name":"{name}","version":"1.0.0","dependencies":{{{dependencies}}}}}"#)
    };
    repo_of(&[
        (
            "Cargo.toml".to_owned(),
            "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n".to_owned(),
        ),
        (
            "package.json".to_owned(),
            r#"{"name":"root","private":true,"workspaces":["a","b"]}"#.to_owned(),
        ),
        ("a/Cargo.toml".to_owned(), cargo("a", a_cargo)),
        ("b/Cargo.toml".to_owned(), cargo("b", b_cargo)),
        ("a/package.json".to_owned(), npm("a", a_npm)),
        ("b/package.json".to_owned(), npm("b", b_npm)),
        (
            "callisto.toml".to_owned(),
            ["a", "b"]
                .iter()
                .zip(targets)
                .map(|(name, to)| format!("[[package]]\nmatch = \"cargo/{name}\"\npublish-to = [{to}]\n"))
                .collect(),
        ),
    ])
}

/// The registry publishes `callisto release --dry-run` plans for every unreleased package, with their waits.
fn planned_publishes(dir: &tempfile::TempDir) -> Result<Vec<(String, usize)>, GraphError> {
    planned_publishes_of(dir, &[])
}

/// [`planned_publishes`] for an explicit selection.
fn planned_publishes_of(
    dir: &tempfile::TempDir,
    selections: &[ReleasePackageId],
) -> Result<Vec<(String, usize)>, GraphError> {
    let locator = crate::IgnoreWalkLocator::new(dir.path());
    let root = super::super::capability::canonical_root(dir.path()).unwrap();
    let workspace = Workspace::load(root, &locator, &RealGitRunner).unwrap();
    let plan = super::super::local::plan_workspace_release_offline(&workspace, selections)?.unwrap();
    Ok(plan
        .intent
        .operations()
        .iter()
        .filter(|operation| {
            matches!(
                operation.id().role,
                callisto_model::ReleaseOperationRole::RegistryPublish { .. }
            )
        })
        .map(|operation| (operation.id().package.to_string(), operation.prerequisites().len()))
        .collect())
}

/// A cycle between manifests the release does not publish orders nothing; one between published ones still fails.
#[test]
fn only_published_manifests_take_part_in_the_publish_cycle_check() {
    let npm_cycle = |to| dual_pair_repo_to([to; 2], "", "", r#""b":"^1.0.0""#, r#""a":"^1.0.0""#);
    assert_eq!(
        planned_publishes(&npm_cycle(r#""crates-io""#)).unwrap(),
        [("cargo/a".to_string(), 0), ("cargo/b".to_string(), 0)]
    );
    let error = planned_publishes(&npm_cycle(r#""npm""#)).unwrap_err();
    assert!(matches!(error, GraphError::Cycle { .. }), "{error:?}");
}

/// A Cargo dependency resolves to the crate, so a crate the release does not publish orders nothing, and the
/// dependent does not fall back to waiting for the package's npm publish.
#[test]
fn a_dependency_on_an_unpublished_crate_waits_for_nothing() {
    let on_b = "[dependencies]\nb = { path = \"../b\", version = \"1.0.0\" }\n";
    let dir = dual_pair_repo_to([r#""crates-io""#, r#""npm""#], on_b, "", "", "");
    assert_eq!(
        planned_publishes(&dir).unwrap(),
        [("cargo/a".to_string(), 0), ("npm/b".to_string(), 0)]
    );
}

/// Only a dependency the selected distribution's own manifest declares, on a distribution that publishes, must be
/// selected with it.
#[test]
fn selection_requires_only_dependencies_in_a_published_manifest() {
    let on_b = "[dependencies]\nb = { path = \"../b\", version = \"1.0.0\" }\n";
    let targets = [r#""crates-io""#, r#""npm""#];
    let only_a = release(&[(Ecosystem::Cargo, "a", "1.0.0")]);

    let npm_edge = dual_pair_repo_to(targets, "", "", r#""b":"^1.0.0""#, "");
    derive(&npm_edge, &only_a).unwrap();

    let unpublished_crate = dual_pair_repo_to(targets, on_b, "", "", "");
    derive(&unpublished_crate, &only_a).unwrap();

    let published = dual_pair_repo_to([r#""crates-io""#; 2], on_b, "", "", "");
    let error = derive(&published, &only_a).unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::ReleaseSelectionInvalid {
                reason: ReleaseSelectionInvalidReason::DependencyNotSelected,
                ..
            }
        ),
        "{error:?}"
    );
}

/// Selecting a dependent whose npm manifest depends on an unreleased package does not require it when the dependent
/// publishes only to Cargo, since no npm publish is created for it.
#[test]
fn a_dependent_that_does_not_publish_its_npm_distribution_needs_no_npm_dependency() {
    let dir = dual_pair_repo_to([r#""crates-io""#, r#""npm""#], "", "", r#""b":"^1.0.0""#, "");
    let a = ReleasePackageId::new(Ecosystem::Cargo, "a").unwrap();
    assert_eq!(planned_publishes_of(&dir, &[a]).unwrap(), [("cargo/a".to_string(), 0)]);

    let both = dual_pair_repo_to([r#""crates-io", "npm""#; 2], "", "", r#""b":"^1.0.0""#, "");
    let npm_a = ReleasePackageId::new(Ecosystem::Npm, "a").unwrap();
    let error = planned_publishes_of(&both, &[npm_a]).unwrap_err();
    assert!(
        matches!(
            error,
            GraphError::ReleaseSelectionInvalid {
                reason: ReleaseSelectionInvalidReason::DependencyNotSelected,
                ..
            }
        ),
        "{error:?}"
    );
}

fn dual_pair_decision() -> ReleaseDecisionV1 {
    release(&[
        (Ecosystem::Cargo, "a", "1.0.0"),
        (Ecosystem::Npm, "a", "1.0.0"),
        (Ecosystem::Cargo, "b", "1.0.0"),
        (Ecosystem::Npm, "b", "1.0.0"),
    ])
}

fn publish_waits(operations: &[ReleaseOperation], ecosystem: Ecosystem, name: &str) -> Vec<(Ecosystem, String)> {
    operations
        .iter()
        .find(|operation| {
            matches!(
                operation.id().role,
                callisto_model::ReleaseOperationRole::RegistryPublish { .. }
            ) && operation.id().package.ecosystem() == ecosystem
                && operation.id().package.name() == name
        })
        .unwrap_or_else(|| panic!("no {ecosystem:?} publish of {name}"))
        .prerequisites()
        .iter()
        .map(|id| (id.package.ecosystem(), id.package.name().to_string()))
        .collect()
}

/// Opposite runtime edges in two ecosystems are not a cycle: each ecosystem's publishes order on their own.
#[test]
fn opposite_edges_in_different_ecosystems_order_instead_of_failing() {
    let dir = dual_pair_repo(
        "[dependencies]\nb = { path = \"../b\", version = \"1.0.0\" }\n",
        "",
        "",
        r#""a":"^1.0.0""#,
    );
    let (_, operations, _, _, _) = derive(&dir, &dual_pair_decision()).unwrap();
    assert_eq!(
        publish_waits(&operations, Ecosystem::Cargo, "a"),
        [(Ecosystem::Cargo, "b".to_string())]
    );
    assert_eq!(
        publish_waits(&operations, Ecosystem::Npm, "b"),
        [(Ecosystem::Npm, "a".to_string())]
    );
    assert_eq!(publish_waits(&operations, Ecosystem::Cargo, "b"), []);
    assert_eq!(publish_waits(&operations, Ecosystem::Npm, "a"), []);
}

/// A dev edge is dropped only when it closes a cycle in its own ecosystem, not through another ecosystem's edge.
#[test]
fn a_dev_edge_is_not_dropped_for_a_cycle_through_another_ecosystem() {
    let dir = dual_pair_repo(
        "[dev-dependencies]\nb = { path = \"../b\", version = \"1.0.0\" }\n",
        "",
        "",
        r#""a":"^1.0.0""#,
    );
    let (_, operations, _, _, _) = derive(&dir, &dual_pair_decision()).unwrap();
    assert_eq!(
        publish_waits(&operations, Ecosystem::Cargo, "a"),
        [(Ecosystem::Cargo, "b".to_string())]
    );
    assert_eq!(
        publish_waits(&operations, Ecosystem::Npm, "b"),
        [(Ecosystem::Npm, "a".to_string())]
    );
}

/// Crates `a` and `b`, npm packages `c` and `d`: Cargo `a -> b -> c` (`a_table` holds `a`'s edge to `b`) and npm
/// `c -> d -> a`. `b -> c` and `d -> a` name a package with no distribution in the declaring ecosystem, so they
/// wait for its other distribution and close a loop no single ecosystem holds.
fn fallback_loop_repo(a_table: &str) -> tempfile::TempDir {
    let cargo = |name: &str, table: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\ndescription = \"x\"\nlicense = \"MIT\"\n{table}")
    };
    let npm = |name: &str, dependencies: &str| {
        format!(r#"{{"name":"{name}","version":"1.0.0","dependencies":{{{dependencies}}}}}"#)
    };
    let target =
        |name: &str, registry: &str| format!("[[package]]\nmatch = \"cargo/{name}\"\npublish-to = [\"{registry}\"]\n");
    repo_of(&[
        (
            "Cargo.toml".to_owned(),
            "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"d\"]\nresolver = \"2\"\n".to_owned(),
        ),
        (
            "package.json".to_owned(),
            r#"{"name":"root","private":true,"workspaces":["a","b","c","d"]}"#.to_owned(),
        ),
        (
            "a/Cargo.toml".to_owned(),
            cargo(
                "a",
                &format!("{a_table}\nb = {{ path = \"../b\", version = \"1.0.0\" }}\n"),
            ),
        ),
        (
            "b/Cargo.toml".to_owned(),
            cargo("b", "[dependencies]\nc = { path = \"../c\", version = \"1.0.0\" }\n"),
        ),
        ("c/Cargo.toml".to_owned(), cargo("c", "")),
        ("d/Cargo.toml".to_owned(), cargo("d", "")),
        ("a/package.json".to_owned(), npm("a", "")),
        ("b/package.json".to_owned(), npm("b", "")),
        ("c/package.json".to_owned(), npm("c", r#""d":"^1.0.0""#)),
        ("d/package.json".to_owned(), npm("d", r#""a":"^1.0.0""#)),
        (
            "callisto.toml".to_owned(),
            [("a", "crates-io"), ("b", "crates-io"), ("c", "npm"), ("d", "npm")]
                .map(|(name, registry)| target(name, registry))
                .join("\n"),
        ),
    ])
}

fn fallback_loop_decision() -> ReleaseDecisionV1 {
    release(&[
        (Ecosystem::Cargo, "a", "1.0.0"),
        (Ecosystem::Cargo, "b", "1.0.0"),
        (Ecosystem::Npm, "c", "1.0.0"),
        (Ecosystem::Npm, "d", "1.0.0"),
    ])
}

/// A dev edge closing a loop through waits on other ecosystems' distributions is dropped, so the release plans.
#[test]
fn a_dev_edge_closing_a_loop_through_fallback_waits_is_dropped() {
    let dir = fallback_loop_repo("[dev-dependencies]");
    let (_, operations, _, _, _) = derive(&dir, &fallback_loop_decision()).unwrap();
    assert_eq!(publish_waits(&operations, Ecosystem::Cargo, "a"), []);
    assert_eq!(
        publish_waits(&operations, Ecosystem::Cargo, "b"),
        [(Ecosystem::Npm, "c".to_string())]
    );
    assert_eq!(
        publish_waits(&operations, Ecosystem::Npm, "d"),
        [(Ecosystem::Cargo, "a".to_string())]
    );
}

/// A runtime loop through waits on other ecosystems' distributions fails with the cycle error naming the packages.
#[test]
fn a_runtime_loop_through_fallback_waits_fails_with_a_cycle_error() {
    let dir = fallback_loop_repo("[dependencies]");
    let error = derive(&dir, &fallback_loop_decision()).unwrap_err();
    assert!(
        matches!(&error, GraphError::Cycle { cycle } if cycle.len() == 5),
        "{error:?}"
    );
}

/// The owner's one physical tag and GitHub release must wait for every registry publish of the package, not
/// just the publish of the manifest that happens to carry the operation's identity.
#[test]
fn a_dual_owners_shared_tag_and_release_wait_for_both_registry_publishes() {
    use callisto_model::ReleaseOperationRole::{ForgePublish, ForgeRelease, RegistryPublish, Tag};

    let dir = dual_owner_repo();
    let decision = dual_owner_decision();
    let (snapshot, operations, _, _, slots) = derive(&dir, &decision).unwrap();
    let intent = ReleaseIntentV1::new(
        decision,
        snapshot,
        ExecutionTrustProfileV1::GitCommit,
        operations,
        slots,
    )
    .unwrap();
    let publish_of = |ecosystem| {
        intent
            .operations()
            .iter()
            .map(|operation| operation.id().clone())
            .find(|id| matches!(id.role, RegistryPublish { .. }) && id.package.ecosystem() == ecosystem)
            .unwrap_or_else(|| panic!("no {ecosystem:?} registry publish"))
    };
    let (cargo, npm) = (publish_of(Ecosystem::Cargo), publish_of(Ecosystem::Npm));

    for (landed, pending) in [(&cargo, &npm), (&npm, &cargo)] {
        let mut state = super::super::super::release_test_support::pending_state(&intent);
        super::super::super::release_test_support::publish_operation(&mut state, landed);
        let eligible = crate::commands::release_execution::eligible_operations(&intent, &state);
        assert!(
            !eligible
                .iter()
                .any(|id| matches!(id.role, Tag | ForgeRelease | ForgePublish)),
            "{landed:?} landed but {pending:?} has not, yet the shared tag or release is eligible: {eligible:?}"
        );
    }

    let mut state = super::super::super::release_test_support::pending_state(&intent);
    super::super::super::release_test_support::publish_operation(&mut state, &cargo);
    super::super::super::release_test_support::publish_operation(&mut state, &npm);
    let eligible = crate::commands::release_execution::eligible_operations(&intent, &state);
    assert!(
        eligible.iter().any(|id| matches!(id.role, Tag)),
        "both publishes landed, so the tag is next: {eligible:?}"
    );
}

fn operations_of(
    operations: &[ReleaseOperation],
    role: callisto_model::ReleaseOperationRole,
) -> Vec<&ReleaseOperation> {
    operations
        .iter()
        .filter(|operation| operation.id().role == role)
        .collect()
}

/// A dual package has one physical tag and one GitHub release, so one operation of each, on the owner.
#[test]
fn a_dual_owner_has_one_tag_and_one_forge_release_and_publish() {
    use callisto_model::ReleaseOperationRole::{ForgePublish, ForgeRelease, Tag};

    let (_, operations, _, _, _) = derive(&dual_owner_repo(), &dual_owner_decision()).unwrap();
    for role in [Tag, ForgeRelease, ForgePublish] {
        let found = operations_of(&operations, role.clone());
        assert_eq!(found.len(), 1, "{role:?}: {found:?}");
        assert_eq!(found[0].id().package.ecosystem(), Ecosystem::Cargo, "{role:?}");
    }
}

/// Selecting only the npm identity makes npm the owner, so the tag is not keyed by a package the run omits.
#[test]
fn a_partial_dual_selection_is_owned_by_the_selected_identity() {
    use callisto_model::ReleaseOperationRole::{ForgePublish, ForgeRelease, Tag};

    let decision = release(&[(Ecosystem::Npm, "dual", "1.0.0")]);
    let (_, operations, _, _, _) = derive(&dual_owner_repo(), &decision).unwrap();
    for role in [Tag, ForgeRelease, ForgePublish] {
        let found = operations_of(&operations, role.clone());
        assert_eq!(found.len(), 1, "{role:?}: {found:?}");
        assert_eq!(found[0].id().package.ecosystem(), Ecosystem::Npm, "{role:?}");
    }
}

/// A dual product's one release carries each configured asset once.
#[test]
fn a_dual_product_with_an_artifact_derives_one_upload() {
    let dir = repo(&[
        ("Cargo.toml", "[workspace]\nmembers = [\"dual\"]\n"),
        (
            "dual/Cargo.toml",
            "[package]\nname = \"dual\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
        ),
        ("dual/package.json", r#"{"name":"dual","version":"1.0.0"}"#),
        (
            "callisto.toml",
            "[release]\nproduct-package = \"cargo/dual\"\nforge-repository = \"example/parity\"\n\n\
                 [[release.artifact]]\npackage = \"cargo/dual\"\ntarget = \"t\"\nasset-name = \"a.tar.gz\"\n\n\
                 [[package]]\nmatch = \"cargo/dual\"\npublish-to = [\"crates-io\", \"npm\", \"github-release\"]\n",
        ),
    ]);
    let ((_, operations, _, _, slots), _) = derive_with_artifact_policy(&dir, &dual_owner_decision()).unwrap();
    assert_eq!(slots.len(), 1, "{slots:?}");
    let uploads: Vec<_> = operations
        .iter()
        .filter(|operation| {
            matches!(
                operation.id().role,
                callisto_model::ReleaseOperationRole::ArtifactUpload { .. }
            )
        })
        .collect();
    assert_eq!(uploads.len(), 1, "{uploads:?}");
    let publish = forge_publish_operation(&operations, "dual");
    assert!(
        publish.prerequisites().contains(uploads[0].id()),
        "the forge publish waits for the upload: {publish:?}"
    );
}

/// A Python release with a pre or dev segment is a forge prerelease even when it also carries a post segment, so
/// creating and adopting the forge release agree with the native classification.
#[test]
fn python_pre_and_dev_releases_are_forge_prereleases_with_or_without_a_post_segment() {
    for (raw, prerelease) in [
        ("1.2.3.post1", false),
        ("1.2.3.post1.dev1", true),
        ("1.2.3rc1.post1", true),
        ("1.2.3rc1.post1.dev1", true),
    ] {
        let dir = repo(&[
            (
                "pyproject.toml",
                &format!("[project]\nname = \"py-lib\"\nversion = \"{raw}\"\n"),
            ),
            (
                "callisto.toml",
                "[[package]]\nmatch = \"pypi/py-lib\"\npublish-to = [\"github-release\"]\n",
            ),
        ]);
        let decision = ReleaseDecisionV1::new(vec![ReleaseDecisionEntry {
            package: ReleasePackageId::new(Ecosystem::Pypi, "py-lib").unwrap(),
            target_version: Version::parse(raw, VersionGrammar::Pep440).unwrap(),
            reasons: vec![ReleaseInclusionReason::ExplicitSelection],
        }])
        .unwrap();
        let (_, _, prepared, _, _) = derive(&dir, &decision).unwrap();
        let flags: Vec<bool> = prepared
            .values()
            .filter_map(|operation| match operation {
                PreparedOperation::ForgeRelease(operation) => Some(operation.prerelease),
                PreparedOperation::ForgePublish(operation) => Some(operation.prerelease),
                _ => None,
            })
            .collect();
        assert_eq!(flags, [prerelease, prerelease], "{raw}");
    }
}
