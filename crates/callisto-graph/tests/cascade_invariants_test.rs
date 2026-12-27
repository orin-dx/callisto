use std::fs;

use callisto_fixtures::git::GitRunner;
use callisto_graph::commands::{plan_version, VersionOptions};
use callisto_graph::error::GraphError;
use callisto_graph::infer::NoInference;
use callisto_graph::locate::IgnoreWalkLocator;
use callisto_graph::Workspace;
use callisto_model::Severity;
use tempfile::tempdir;

/// When linked-group convergence raises a member's severity without changing its target version (in pre-mode or
/// pre-exit), the solver must re-enqueue that member so its peer dependents still escalate to major.
#[test]
fn linked_group_severity_escalation_propagates_peer_escalation_in_pre_mode_and_exit() {
    for mode in ["pre", "exit"] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        callisto_fixtures::git::init_repo(root);
        fs::write(
            root.join("package.json"),
            r#"{"name":"root","private":true,"workspaces":["packages/*"]}"#,
        )
        .unwrap();
        fs::write(
            root.join("callisto.toml"),
            "[cascade]\npeer-escalation = true\n\n[[linked-group]]\nname = \"ab\"\nmembers = [\"npm/a\", \"npm/b\"]\n",
        )
        .unwrap();
        for (name, version, peer) in [
            ("x", "1.0.0", None),
            ("a", "2.0.0-alpha.0", Some("x")),
            ("b", "2.0.0-alpha.0", None),
            ("c", "1.0.0", Some("b")),
        ] {
            let pkg_dir = root.join("packages").join(name);
            fs::create_dir_all(&pkg_dir).unwrap();
            let peer_block = match peer {
                Some(dep) => format!(r#","peerDependencies":{{"{dep}":"^1.0.0"}}"#),
                None => String::new(),
            };
            fs::write(
                pkg_dir.join("package.json"),
                format!(r#"{{"name":"{name}","version":"{version}"{peer_block}}}"#),
            )
            .unwrap();
        }
        fs::create_dir_all(root.join(".changeset")).unwrap();
        fs::write(
            root.join(".changeset/pre.json"),
            format!(
                r#"{{"mode":"{mode}","tag":"alpha","initialVersions":{{"a":"1.0.0","b":"1.0.0"}},"changesets":[]}}"#
            ),
        )
        .unwrap();
        fs::write(
            root.join(".changeset/change.md"),
            "---\n\"x\": major\n\"b\": patch\n---\n\nMajor x and patch b.\n",
        )
        .unwrap();

        let locator = IgnoreWalkLocator::new(root);
        let ws = Workspace::load(root.to_path_buf(), &locator, &GitRunner).unwrap();
        let plan = plan_version(&ws, &NoInference, &VersionOptions::default()).unwrap();

        let severity_of = |name: &str| plan.bumps.iter().find(|b| b.package.name() == name).map(|b| b.severity);
        assert_eq!(severity_of("a"), Some(Severity::Major), "mode={mode}");
        assert_eq!(severity_of("b"), Some(Severity::Major), "mode={mode}");
        assert_eq!(
            severity_of("c"),
            Some(Severity::Major),
            "peer dependent C must escalate to Major when linked group raises B to Major (mode={mode})"
        );
    }
}

/// Nested pnpm workspace under a Cargo root resolves `workspace:^1.0.0` instead of downgrading it to Opaque.
#[test]
fn nested_pnpm_workspace_cascades_and_rewrites_workspace_protocol() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
    fs::write(root.join("callisto.toml"), "").unwrap();
    fs::create_dir_all(root.join("js/packages/lib")).unwrap();
    fs::create_dir_all(root.join("js/packages/app")).unwrap();
    fs::write(root.join("js/pnpm-workspace.yaml"), "packages:\n  - packages/*\n").unwrap();
    fs::write(
        root.join("js/packages/lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        root.join("js/packages/app/package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"lib":"workspace:^1.0.0"}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join(".changeset")).unwrap();
    fs::write(
        root.join(".changeset/bump-lib.md"),
        "---\n\"lib\": major\n---\n\nBreaking change.\n",
    )
    .unwrap();

    let locator = IgnoreWalkLocator::new(root);
    let ws = Workspace::load(root.to_path_buf(), &locator, &GitRunner).unwrap();
    let plan = plan_version(&ws, &NoInference, &VersionOptions::default()).unwrap();

    assert!(
        plan.bumps.iter().any(|b| b.package.name() == "app"),
        "nested app must cascade when workspace:^1.0.0 no longer covers 2.0.0; bumps: {:?}",
        plan.bumps
    );
    assert!(
        plan.rewrites
            .iter()
            .any(|r| r.key.name == "lib" && r.to.render() == "workspace:^2.0.0"),
        "expected lib rewrite to workspace:^2.0.0, got {:?}",
        plan.rewrites
    );
}

/// Upper-bound-only `<=1.5.0` specs must neither shrink on floor-raise nor silently lift on out-of-range.
#[test]
fn upper_bound_only_specs_do_not_shrink_or_bypass_unrewritable_range() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("crates/foo")).unwrap();
    fs::create_dir_all(root.join("crates/app")).unwrap();
    fs::write(
        root.join("crates/foo/Cargo.toml"),
        "[package]\nname = \"foo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    fs::write(
        root.join("crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"1.0.0\"\n\n[dependencies]\nfoo = { path = \"../foo\", version = \"<=1.5.0\" }\n",
    )
    .unwrap();
    fs::create_dir_all(root.join(".changeset")).unwrap();
    fs::write(
        root.join(".changeset/both.md"),
        "---\n\"foo\": minor\n\"app\": patch\n---\n\nMinor foo, patch app.\n",
    )
    .unwrap();

    let locator = IgnoreWalkLocator::new(root);
    let ws = Workspace::load(root.to_path_buf(), &locator, &GitRunner).unwrap();
    let plan = plan_version(&ws, &NoInference, &VersionOptions::default()).unwrap();
    assert!(
        plan.rewrites.is_empty(),
        "<=1.5.0 must not shrink to <=1.1.0 on floor-raise, got {:?}",
        plan.rewrites
    );

    fs::write(
        root.join(".changeset/both.md"),
        "---\n\"foo\": major\n---\n\nMajor foo.\n",
    )
    .unwrap();
    let ws = Workspace::load(root.to_path_buf(), &locator, &GitRunner).unwrap();
    let err = plan_version(&ws, &NoInference, &VersionOptions::default()).unwrap_err();
    assert!(
        matches!(err, GraphError::UnrewritableRange { .. }),
        "expected UnrewritableRange when 2.0.0 exceeds <=1.5.0, got {err:?}"
    );
}
