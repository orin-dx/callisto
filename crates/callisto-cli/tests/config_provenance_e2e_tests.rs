//! End-to-end coverage for the ConfigProvenance rendering fix: before it,
//! `render_version`'s text output never consulted `BumpRecord.governed_by`,
//! so an operator running the real CLI had no way to see which
//! `callisto.toml` key (or default) drove a cascade bump. The in-process
//! unit test next to the fix (`render/mod.rs`) proves `render_version`
//! itself is wired correctly against a hand-built `VersionReport`; this
//! test proves the attribution line survives all the way from a real
//! dependency graph, through the cascade solver, to the actual text a user
//! sees on stdout.

use std::path::Path;

fn callisto_bin() -> &'static str {
    env!("CARGO_BIN_EXE_callisto")
}

fn git_init(root: &Path) {
    callisto_fixtures::git::init_repo(root);
}

fn git_commit_all(root: &Path, message: &str) {
    assert!(callisto_fixtures::git::git_command()
        .args(["add", "-A"])
        .current_dir(root)
        .status()
        .unwrap()
        .success());
    assert!(callisto_fixtures::git::git_command()
        .args(["commit", "-q", "-m", message])
        .current_dir(root)
        .status()
        .unwrap()
        .success());
}

fn run_callisto_text(root: &Path, args: &[&str]) -> String {
    let output = callisto_fixtures::git::fixture_command(callisto_bin())
        .arg("--cwd")
        .arg(root)
        .args(args)
        .output()
        .expect("failed to spawn callisto binary");
    assert!(
        output.status.success(),
        "callisto {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A cascade-driven bump (upstream-crate goes major, downstream-crate's
/// `"1.0"` requirement does not cover it) must print a "governed by
/// [cascade].bump-severity" attribution line beneath the bump in the real
/// text renderer a user sees -- not just in a hand-constructed
/// `VersionReport` fed directly to `render_version` in a unit test.
#[test]
fn version_dry_run_text_output_shows_cascade_attribution_for_a_real_dependency_graph() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git_init(root);

    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/upstream-crate\", \"crates/downstream-crate\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    std::fs::create_dir_all(root.join("crates/upstream-crate/src")).unwrap();
    std::fs::write(
        root.join("crates/upstream-crate/Cargo.toml"),
        "[package]\nname = \"upstream-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("crates/upstream-crate/src/lib.rs"), "pub fn hello() {}\n").unwrap();

    std::fs::create_dir_all(root.join("crates/downstream-crate/src")).unwrap();
    std::fs::write(
        root.join("crates/downstream-crate/Cargo.toml"),
        "[package]\nname = \"downstream-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\nupstream-crate = { path = \"../upstream-crate\", version = \"1.0\" }\n",
    )
    .unwrap();
    std::fs::write(root.join("crates/downstream-crate/src/lib.rs"), "pub fn world() {}\n").unwrap();

    git_commit_all(root, "Initial commit");

    let add_out = run_callisto_text(
        root,
        &[
            "add",
            "--package",
            "cargo/upstream-crate:major",
            "--summary",
            "breaking change",
        ],
    );
    assert!(add_out.contains("Added changeset"), "add did not succeed: {add_out}");

    let plan_text = run_callisto_text(root, &["version", "--dry-run"]);

    assert!(
        plan_text.contains("upstream-crate 1.0.0"),
        "upstream-crate's own bump must be listed: {plan_text}"
    );
    assert!(
        plan_text.contains("downstream-crate"),
        "downstream-crate must cascade since its \"1.0\" requirement no longer covers 2.0.0: {plan_text}"
    );
    assert!(
        plan_text.contains("governed by [cascade].bump-severity = patch (default)"),
        "the cascade-driven bump must print its ConfigProvenance attribution line in real CLI text output: {plan_text}"
    );

    // Writing the default value is still an explicit setting.
    std::fs::write(root.join("callisto.toml"), "[cascade]\nbump-severity = \"patch\"\n").unwrap();
    let plan_text = run_callisto_text(root, &["version", "--dry-run"]);
    assert!(
        plan_text.contains("governed by [cascade].bump-severity = patch\n"),
        "{plan_text}"
    );
}

/// The `[DRY-RUN]` marker and the `render_version` plan body are written independently; both must reach stdout.
#[test]
fn version_dry_run_text_output_prints_dry_run_header_and_plan_body() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git_init(root);

    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/solo-crate\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    std::fs::create_dir_all(root.join("crates/solo-crate/src")).unwrap();
    std::fs::write(
        root.join("crates/solo-crate/Cargo.toml"),
        "[package]\nname = \"solo-crate\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("crates/solo-crate/src/lib.rs"), "pub fn hi() {}\n").unwrap();

    git_commit_all(root, "Initial commit");

    let add_out = run_callisto_text(
        root,
        &[
            "add",
            "--package",
            "cargo/solo-crate:minor",
            "--summary",
            "a new feature",
        ],
    );
    assert!(add_out.contains("Added changeset"), "add did not succeed: {add_out}");

    let plan_text = run_callisto_text(root, &["version", "--dry-run"]);

    assert!(
        plan_text.contains("[DRY-RUN] Version Plan Calculated (no files modified):"),
        "dry-run must print the [DRY-RUN] marker line before the plan body: {plan_text}"
    );
    assert!(
        plan_text.contains("Version Plan:"),
        "dry-run must print render_version's \"Version Plan:\" header: {plan_text}"
    );
    assert!(
        plan_text.contains("solo-crate 1.0.0 → 1.1.0"),
        "dry-run must print the package's bump line with its from and to versions: {plan_text}"
    );

    let manifest_after = std::fs::read_to_string(root.join("crates/solo-crate/Cargo.toml")).unwrap();
    assert!(
        manifest_after.contains("version = \"1.0.0\""),
        "dry-run must not write the bumped version to disk: {manifest_after}"
    );
}
