//! Releases always go to `origin`: `[release]` takes neither `forge-repository` nor profiles.

use std::fs;

const HEAD: &str = "[release]\nproduct-package = \"cargo/core-crate\"\n";
const ARTIFACTS: &str = "\n[[release.artifact]]\npackage = \"cargo/core-crate\"\ntarget = \"aarch64-apple-darwin\"\nasset-name = \"callisto-aarch64-apple-darwin.tar.gz\"\n\n[[release.artifact]]\npackage = \"cargo/core-crate\"\ntarget = \"x86_64-unknown-linux-gnu\"\nasset-name = \"callisto-x86_64-unknown-linux-gnu.tar.gz\"\n\n[[release.artifact]]\npackage = \"cargo/core-crate\"\ntarget = \"x86_64-unknown-linux-musl\"\nasset-name = \"callisto-x86_64-unknown-linux-musl.tar.gz\"\n\n[[release.artifact]]\npackage = \"cargo/core-crate\"\ntarget = \"wasm32-wasip1\"\nasset-name = \"callisto-moon.wasm\"\n";

use callisto_fixtures::git::run_git as git;

/// Runs `callisto status` over `[release]` with `keys`, its artifacts, then `fragment`.
fn status_with(keys: &str, fragment: &str) -> (bool, Vec<String>, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    callisto_fixtures::git::init_repo(root);
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/core\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("crates/core/src")).unwrap();
    fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core-crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(root.join("crates/core/src/lib.rs"), "\n").unwrap();
    fs::write(root.join("callisto.toml"), format!("{HEAD}{keys}{ARTIFACTS}{fragment}")).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "initial"]);
    let out = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args(["--format", "json", "--cwd", root.to_str().unwrap(), "status"])
        .output()
        .unwrap();
    let mut codes = Vec::new();
    for stream in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(stream);
        for token in text.split(|c: char| !c.is_ascii_alphanumeric()) {
            if token.len() == 4 && token.starts_with('E') && token[1..].chars().all(|c| c.is_ascii_digit()) {
                codes.push(token.to_owned());
            }
        }
    }
    codes.sort();
    codes.dedup();
    let detail = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), codes, detail)
}

/// Runs `callisto <args>` from a directory that does not exist, so any workspace load would fail.
fn without_workspace(args: &[&str]) -> std::process::Output {
    callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args(["--cwd", "/nonexistent/callisto-workspace"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn release_plan_rejects_profile_as_an_unknown_argument() {
    let out = without_workspace(&["release", "plan", "--profile", "production", "--out", "i.json"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("unexpected argument '--profile'"), "{err}");
}

#[test]
fn release_execute_rejects_profile_as_an_unknown_argument() {
    let out = without_workspace(&[
        "release",
        "execute",
        "--profile",
        "production",
        "--intent",
        "i.json",
        "--receipt",
        "r.json",
        "--orchestration-revision",
        &"a".repeat(40),
    ]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("unexpected argument '--profile'"), "{err}");
}

/// The moved key fails loudly, naming its replacement.
#[test]
fn release_forge_repository_is_rejected_naming_changelog_repository() {
    let (ok, codes, detail) = status_with("forge-repository = \"org/one\"\n", "");
    assert!(!ok && codes == ["E325"], "codes {codes:?}: {detail}");
    assert!(detail.contains("`[changelog] repository`"), "{detail}");
}

/// The old `[release.profiles]` table is gone: it is an unknown key, named in the error.
#[test]
fn a_release_profile_table_is_rejected() {
    for profile in ["production", "rehearsal"] {
        let (ok, _, detail) = status_with(
            "",
            &format!("\n[release.profiles.{profile}]\nproduct-package = \"cargo/core-crate\"\n"),
        );
        assert!(!ok && detail.contains("profiles"), "{profile}: ok={ok}: {detail}");
    }
}
