use std::fs;

use callisto_fixtures::git::GitRunner;
use callisto_graph::commands::snapshot::plan_snapshot;
use callisto_graph::commands::{status, StatusOptions};
use callisto_graph::infer::NoInference;
use callisto_graph::locate::IgnoreWalkLocator;
use callisto_graph::Workspace;
use callisto_model::DiagnosticCode;
use tempfile::tempdir;

fn commit_all(root: &std::path::Path) {
    callisto_fixtures::git::init_repo(root);
    for args in [vec!["add", "."], vec!["commit", "-q", "-m", "init"]] {
        let out = callisto_fixtures::git::git_command()
            .args(&args)
            .current_dir(root)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed");
    }
}

/// `callisto status` in v3 pre-exit mode with an archived changeset naming a removed package reports an
/// `UnknownPackage` diagnostic instead of aborting with a hard error.
#[test]
fn status_reports_diagnostic_for_unknown_package_in_v3_pre_exit_archive() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"root","private":true,"workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("packages/kept")).unwrap();
    fs::write(
        root.join("packages/kept/package.json"),
        r#"{"name":"kept","version":"1.0.0-alpha.0"}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join(".changeset/pre")).unwrap();
    fs::write(root.join(".changeset/pre.json"), r#"{"mode":"exit","tag":"alpha"}"#).unwrap();
    fs::write(
        root.join(".changeset/pre/removed.md"),
        "---\n\"removed-pkg\": patch\n---\n\nOld archived change.\n",
    )
    .unwrap();
    commit_all(root);

    let locator = IgnoreWalkLocator::new(root);
    let ws = Workspace::load(root.to_path_buf(), &locator, &GitRunner).unwrap();
    let report = status(&ws, &NoInference, &StatusOptions::default())
        .expect("status must return a report with diagnostics rather than hard-erroring");

    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::UnknownPackage),
        "expected UnknownPackage diagnostic, got {:?}",
        report.diagnostics
    );
}

/// `plan_snapshot` surfaces `snapshot_rewrites` diagnostics (such as `CatalogSpecNotRewritten`) on `SnapshotReport`.
#[test]
fn snapshot_report_surfaces_rewrite_diagnostics() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("pnpm-workspace.yaml"), "packages:\n  - packages/*\n").unwrap();
    fs::create_dir_all(root.join("packages/lib")).unwrap();
    fs::create_dir_all(root.join("packages/app")).unwrap();
    fs::write(
        root.join("packages/lib/package.json"),
        r#"{"name":"lib","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::write(
        root.join("packages/app/package.json"),
        r#"{"name":"app","version":"1.0.0","dependencies":{"lib":"catalog:"}}"#,
    )
    .unwrap();
    commit_all(root);

    let locator = IgnoreWalkLocator::new(root);
    let ws = Workspace::load(root.to_path_buf(), &locator, &GitRunner).unwrap();
    let (_plan, report) = plan_snapshot(&ws, "canary").unwrap();

    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::CatalogSpecNotRewritten),
        "expected CatalogSpecNotRewritten in SnapshotReport.diagnostics, got {:?}",
        report.diagnostics
    );
}
